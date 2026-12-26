//! End-to-end integration tests for Wave 15B #2:
//! - First-hour loading screen clean-room hint deck rotation, monotonic `smooth_progress_01`,
//!   and region display banner lookup (`loading_screen.rs`)
//! - Boss intro splash title card timeline (`Idle -> SlideIn -> Hold -> SlideOut -> Done`),
//!   ease-out slide, ink-frame alpha, slow-mo envelope, NaN/zero-dt safety, and first-hour boss
//!   descriptor table (`titlecard_textures.rs`)
//! - Save-slot / character picker rich summary formatting, Unicode/empty-field safety, and
//!   deterministic sorting (`Recent`, `Level`, `Name`, `Slot`) (`load_character_movie.rs`)
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::collections::BTreeSet;
use std::path::PathBuf;

use ow_host::load_character_movie::{
    CharacterPickerSortMode, LoadCharacterEntry, LoadCharacterState, LoadCharacterStrings,
    format_currency_commas, human_readable_map_name, sort_save_entries,
};
use ow_host::loading_screen::{
    LoadingHintDeck, region_display_banner, region_hint_pool, smooth_progress_01,
};
use ow_host::pause_movie::VaultHunterClass;
use ow_host::titlecard_textures::{
    BossTitleCardPhase, BossTitleCardTimeline, FIRST_HOUR_BOSS_DESCRIPTORS,
    lookup_boss_descriptor,
};
use ow_save::bl2_sav::{Bl2MissionPlaythrough, Bl2SavSummary, CharacterClass};
use ow_save::model::{PlayerSaveGame, SaveMissionRecord};

// ------------------------------------------------------------------------------------------------
// 1. Loading Screen: Non-Repeating Hint Rotation, Region Banners & Monotonic Progress
// ------------------------------------------------------------------------------------------------

#[test]
fn region_display_banner_maps_all_first_hour_regions_and_unknown_maps() {
    let cases = [
        ("Glacial_P", "WINDSHEAR WASTE", "Glacial_P", true),
        ("SouthernShelf_P", "SOUTHERN SHELF", "SouthernShelf_P", true),
        ("Ice_P", "THREE HORNS - DIVIDE", "Ice_P", true),
        ("Sanctuary_P", "SANCTUARY", "Sanctuary_P", true),
        ("CustomSynthMap_P", "CUSTOM SYNTH MAP", "CustomSynthMap_P", false),
    ];

    for (input, expected_title, expected_stem, expected_first_hour) in cases {
        let banner = region_display_banner(input);
        assert_eq!(banner.title, expected_title, "banner title for {input}");
        assert_eq!(banner.package_stem, expected_stem, "package stem for {input}");
        assert_eq!(
            banner.is_first_hour_region, expected_first_hour,
            "first-hour flag for {input}"
        );
    }
}

#[test]
fn loading_hint_deck_never_repeats_within_cycle_or_across_boundary() {
    for map_name in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
        let pool = region_hint_pool(map_name);
        assert!(pool.len() >= 8, "expected region + general hints for {map_name}");

        let mut deck = LoadingHintDeck::for_map(map_name, 0x5eed_cafe_1234);
        assert_eq!(deck.total_hints(), pool.len());
        assert_eq!(deck.remaining_in_cycle(), pool.len());
        assert_eq!(deck.region_banner().package_stem, map_name);

        // Draw one complete cycle: every hint must appear exactly once.
        let mut seen = BTreeSet::new();
        let mut last = "";
        for i in 0..pool.len() {
            let hint = deck.next_hint();
            assert!(!hint.is_empty(), "hint should not be empty for {map_name}");
            assert!(
                seen.insert(hint),
                "duplicate hint '{hint}' at draw {i} for {map_name}"
            );
            assert_eq!(deck.peek_current(), hint);
            last = hint;
        }
        assert_eq!(deck.remaining_in_cycle(), 0);
        assert_eq!(seen.len(), pool.len());
        assert_eq!(deck.cycle(), 0);

        // First draw of cycle 1 must NOT repeat the last draw of cycle 0.
        let first_next_cycle = deck.next_hint();
        assert_eq!(deck.cycle(), 1);
        assert_ne!(
            first_next_cycle, last,
            "back-to-back repeat across cycle boundary for {map_name}"
        );

        // Reset with the same seed reproduces the exact same first hint.
        let mut deck_a = LoadingHintDeck::for_map(map_name, 42);
        let mut deck_b = LoadingHintDeck::for_map(map_name, 42);
        for _ in 0..pool.len() {
            assert_eq!(deck_a.next_hint(), deck_b.next_hint());
        }
        deck.reset_with_seed(42);
        assert_eq!(deck.cycle(), 0);
        assert_eq!(deck.remaining_in_cycle(), pool.len());
    }
}

#[test]
fn smooth_progress_01_is_monotonic_bounded_and_nan_safe() {
    // Non-finite inputs and zero/negative dt never panic or go backward.
    let from_nan = smooth_progress_01(f32::NAN, 0.5, 0.016);
    assert!(from_nan.is_finite() && (0.0..=0.5).contains(&from_nan), "got {from_nan}");
    assert_eq!(smooth_progress_01(0.4, f32::NAN, 0.016), 0.4);
    assert_eq!(smooth_progress_01(0.4, 0.8, f32::NAN), 0.4);
    assert_eq!(smooth_progress_01(0.4, 0.8, f32::INFINITY), 0.4);
    assert_eq!(smooth_progress_01(0.4, 0.8, 0.0), 0.4);
    assert_eq!(smooth_progress_01(0.4, 0.8, -0.5), 0.4);

    // Strictly never slides backward even when target drops below current.
    assert_eq!(smooth_progress_01(0.75, 0.10, 0.05), 0.75);
    assert_eq!(smooth_progress_01(0.95, 0.0, 0.25), 0.95);

    // Monotonic convergence from 0.0 -> 1.0 over stepped targets.
    let mut progress = 0.0_f32;
    let targets = [0.25_f32, 0.10, 0.55, 0.50, 0.85, 1.0];
    for &tgt in &targets {
        for _ in 0..24 {
            let next = smooth_progress_01(progress, tgt, 1.0 / 60.0);
            assert!(
                next >= progress && (0.0..=1.0).contains(&next),
                "progress must stay monotonic in [0,1]: {progress} -> {next} (target {tgt})"
            );
            progress = next;
        }
    }
    assert!((progress - 1.0).abs() <= 0.002, "expected convergence to 1.0, got {progress}");
}

// ------------------------------------------------------------------------------------------------
// 2. Boss Title Card Timeline & First-Hour Descriptor Table
// ------------------------------------------------------------------------------------------------

#[test]
fn boss_titlecard_timeline_full_lifecycle_and_safety() {
    let mut tl = BossTitleCardTimeline::new(0.4, 1.2, 0.4);
    assert_eq!(tl.phase(), BossTitleCardPhase::Idle);
    assert!(!tl.is_active());
    assert!(!tl.is_done());

    let idle = tl.snapshot();
    assert_eq!(idle.ink_frame_alpha, 0.0);
    assert_eq!(idle.card_alpha, 0.0);
    assert_eq!(idle.slow_mo_weight, 0.0);

    // Trigger -> SlideIn.
    tl.trigger("KnuckleDragger");
    assert_eq!(tl.phase(), BossTitleCardPhase::SlideIn);
    assert_eq!(tl.boss_slug(), "knuckle_dragger");
    assert!(tl.is_active());

    // Zero, negative, NaN, and Inf dt must be harmless no-ops.
    let before = tl.elapsed_sec();
    for bad_dt in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let snap = tl.advance(bad_dt);
        assert_eq!(tl.elapsed_sec(), before);
        assert!(snap.slide_offset_x.is_finite());
        assert!(snap.ink_frame_alpha.is_finite());
        assert!(snap.slow_mo_weight.is_finite());
    }

    // Advance through SlideIn -> Hold -> SlideOut -> Done, recording phases & slow-mo peak.
    let mut saw_slide_in = false;
    let mut saw_hold = false;
    let mut saw_slide_out = false;
    let mut max_slow_mo = 0.0_f32;
    let mut prev_slide_in_x = -1.0_f32;

    for _ in 0..200 {
        let snap = tl.advance(0.02);
        assert!((0.0..=1.0).contains(&snap.ink_frame_alpha));
        assert!((0.0..=1.0).contains(&snap.card_alpha));
        assert!((0.0..=1.0).contains(&snap.slow_mo_weight));
        assert!((0.0..=1.0).contains(&snap.progress_01));
        if snap.slow_mo_weight > max_slow_mo {
            max_slow_mo = snap.slow_mo_weight;
        }
        match snap.phase {
            BossTitleCardPhase::SlideIn => {
                saw_slide_in = true;
                assert!(snap.slide_offset_x >= prev_slide_in_x);
                prev_slide_in_x = snap.slide_offset_x;
            }
            BossTitleCardPhase::Hold => {
                saw_hold = true;
                assert!((snap.ink_frame_alpha - 1.0).abs() < 1e-5);
                assert!((snap.card_alpha - 1.0).abs() < 1e-5);
            }
            BossTitleCardPhase::SlideOut => {
                saw_slide_out = true;
            }
            BossTitleCardPhase::Done => break,
            BossTitleCardPhase::Idle => panic!("should never return to Idle while advancing"),
        }
    }

    assert!(saw_slide_in && saw_hold && saw_slide_out);
    assert!(max_slow_mo > 0.5 && max_slow_mo <= 1.0, "max slow_mo={max_slow_mo}");
    assert_eq!(tl.phase(), BossTitleCardPhase::Done);
    assert!(tl.is_done());
    assert!(!tl.is_active());

    let done = tl.snapshot();
    assert_eq!(done.ink_frame_alpha, 0.0);
    assert_eq!(done.card_alpha, 0.0);
    assert_eq!(done.slow_mo_weight, 0.0);
    assert_eq!(done.progress_01, 1.0);

    // Re-trigger and skip_to_done / reset.
    tl.trigger("CaptainFlynt");
    assert_eq!(tl.boss_slug(), "captain_flynt");
    tl.skip_to_done();
    assert!(tl.is_done());
    tl.reset();
    assert_eq!(tl.phase(), BossTitleCardPhase::Idle);
    assert!(tl.boss_slug().is_empty());
}

#[test]
fn first_hour_boss_descriptors_cover_all_eight_encounters_cleanly() {
    assert_eq!(FIRST_HOUR_BOSS_DESCRIPTORS.len(), 8);
    let required = [
        ("KnuckleDragger", "knuckle_dragger", "Tex_TCNames_Knuckledragger"),
        ("BoomBewm", "boom_bewm", "Tex_TCNames_BoomBoom"),
        ("CaptainFlynt", "captain_flynt", "Tex_TCNames_CaptainFlint"),
        ("BadMaw", "bad_maw", "Tex_TCNames_BadMaw"),
        ("SavageLee", "savage_lee", "Tex_TCNames_SavageLee"),
        ("Boll", "boll", "Tex_TCNames_Boll"),
        ("Midgemong", "midge_mong", "Tex_TCNames_Midgemong"),
        ("DocMercy", "doc_mercy", "Tex_TCNames_DocMercy"),
    ];

    for (query, expected_slug, expected_tex) in required {
        let desc = lookup_boss_descriptor(query)
            .unwrap_or_else(|| panic!("missing boss descriptor for {query}"));
        assert_eq!(desc.slug, expected_slug);
        assert_eq!(desc.cooked_names_texture, expected_tex);
        assert!(desc.cooked_bg_texture.starts_with("Tex_TCBackgrounds_"));
        assert!(!desc.neutral_subtitle.is_empty());
        assert!(!desc.display_name.is_empty());
        assert!(!desc.region_map.is_empty());
    }

    assert!(lookup_boss_descriptor("").is_none());
    assert!(lookup_boss_descriptor("UnknownSynthBoss").is_none());
}

// ------------------------------------------------------------------------------------------------
// 3. Save Slot / Character Picker Formatting & Deterministic Sorting
// ------------------------------------------------------------------------------------------------

fn synth_owsv_entry(
    slot: u32,
    name: &str,
    class_path: &str,
    level: u32,
    map: &str,
    cash: u32,
    eridium: u32,
    play_time: f64,
    mission: &str,
) -> LoadCharacterEntry {
    let mut save = PlayerSaveGame::new(slot);
    save.character.character_name = name.to_string();
    save.character.character_class = class_path.to_string();
    save.character.level = level;
    save.campaign.current_map = map.to_string();
    save.wallet.money = cash;
    save.wallet.eridium = eridium;
    save.world.play_time_seconds = play_time;
    if !mission.is_empty() {
        let mut rec = SaveMissionRecord::default();
        rec.mission_path = mission.to_string();
        rec.status = ow_save::model::SaveMissionStatus::Active;
        rec.active_tracked = true;
        save.missions.push(rec);
    }
    LoadCharacterEntry::from_owsv(PathBuf::from(format!("slot_{slot}.owsv")), Some(slot), save, false)
}

fn synth_bl2_entry() -> LoadCharacterEntry {
    let mut summary = Bl2SavSummary::default();
    summary.character_class = CharacterClass::Assassin;
    summary.character_name = "  ".to_string(); // Empty/whitespace name triggers safe fallback
    summary.exp_level = 19;
    summary.money = 123_456;
    summary.eridium = 42;
    summary.save_game_id = 7;
    summary.total_play_time_seconds = 5400;
    summary.last_traveled_teleporter = "Ice_P".to_string();
    let mut pt = Bl2MissionPlaythrough::default();
    pt.active_mission = "GD_Missions.Synth_Plan_B".to_string();
    summary.mission_playthroughs.push(pt);
    LoadCharacterEntry::from_bl2_sav(PathBuf::from("Save0007.sav"), summary, false)
}

#[test]
fn human_readable_map_names_and_currency_formatting() {
    assert_eq!(human_readable_map_name("Glacial_P"), "Windshear Waste");
    assert_eq!(human_readable_map_name("SouthernShelf_P"), "Southern Shelf");
    assert_eq!(human_readable_map_name("Ice_P"), "Three Horns - Divide");
    assert_eq!(human_readable_map_name("Sanctuary_P"), "Sanctuary");
    assert_eq!(human_readable_map_name(""), "Pandora");
    assert_eq!(format_currency_commas(0), "0");
    assert_eq!(format_currency_commas(950), "950");
    assert_eq!(format_currency_commas(12_345), "12,345");
    assert_eq!(format_currency_commas(1_234_567), "1,234,567");
}

#[test]
fn character_picker_rich_summaries_and_all_sort_modes() {
    let strings = LoadCharacterStrings::default();
    let e_slot3 = synth_owsv_entry(
        3,
        "Élodie",
        "GD_Siren.Character.CharClass_Siren",
        12,
        "Sanctuary_P",
        4_500,
        18,
        1_800.0,
        "GD_Missions.Synth_Hub_Check",
    );
    let e_slot1 = synth_owsv_entry(
        1,
        "alpha",
        "GD_Soldier.Character.CharClass_Soldier",
        5,
        "SouthernShelf_P",
        320,
        0,
        900.0,
        "",
    );
    let e_slot2 = synth_owsv_entry(
        2,
        "Zed",
        "GD_Mercenary.Character.CharClass_Mercenary",
        25,
        "Glacial_P",
        98_765,
        75,
        10_000.0,
        "GD_Missions.Synth_First_Steps",
    );
    let e_bl2 = synth_bl2_entry();

    // Rich summary checks including Unicode name and empty-field fallback.
    let s3 = e_slot3.format_slot_summary();
    assert_eq!(s3.slot_label, "Slot 3");
    assert_eq!(s3.character_name, "Élodie");
    assert_eq!(s3.level_label, "Lv.12");
    assert_eq!(s3.map_name, "Sanctuary");
    assert_eq!(s3.currency_readout, "$4,500 | 18 Eridium");
    assert_eq!(s3.active_mission, "Synth_Hub_Check");
    assert!(s3.summary_line.contains("Élodie"));
    assert!(s3.summary_line.contains("Sanctuary"));

    let s_bl2 = e_bl2.format_slot_summary();
    assert_eq!(s_bl2.slot_label, "Slot 7");
    assert!(!s_bl2.character_name.trim().is_empty());
    assert_eq!(s_bl2.map_name, "Three Horns - Divide");
    assert_eq!(s_bl2.currency_readout, "$123,456 | 42 Eridium");
    assert_eq!(s_bl2.active_mission, "Synth_Plan_B");

    // Direct sort_save_entries across all 4 modes.
    let mut list = vec![e_slot3, e_slot1, e_slot2, e_bl2];
    sort_save_entries(&mut list, CharacterPickerSortMode::Recent);
    assert_eq!(list[0].slot_number(), Some(2));
    assert_eq!(list[1].slot_number(), Some(7));
    assert_eq!(list[2].slot_number(), Some(3));
    assert_eq!(list[3].slot_number(), Some(1));

    sort_save_entries(&mut list, CharacterPickerSortMode::Level);
    assert_eq!(list[0].level, 25);
    assert_eq!(list[1].level, 19);
    assert_eq!(list[2].level, 12);
    assert_eq!(list[3].level, 5);

    sort_save_entries(&mut list, CharacterPickerSortMode::Slot);
    assert_eq!(list[0].slot_number(), Some(1));
    assert_eq!(list[1].slot_number(), Some(2));
    assert_eq!(list[2].slot_number(), Some(3));
    assert_eq!(list[3].slot_number(), Some(7));

    sort_save_entries(&mut list, CharacterPickerSortMode::Name);
    assert_eq!(list[0].character_name, "alpha");
    assert_eq!(list[3].character_name, "Élodie"); // Unicode lowercase 'é' sorts after ASCII 'z'

    // LoadCharacterState::sort_entries keeps CreateNew rows grouped at the end.
    list.push(LoadCharacterEntry::create_new(VaultHunterClass::Siren, &strings));
    let mut st = LoadCharacterState::new(list, strings, 3);
    st.set_selection(2);
    let selected_name = st.selected_entry().unwrap().character_name.clone();
    st.sort_entries(CharacterPickerSortMode::Level);
    assert!(st.entries.last().unwrap().is_create_new());
    assert_eq!(st.entries[0].level, 25);
    assert_eq!(st.selected_entry().unwrap().character_name, selected_name);
}
