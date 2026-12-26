//! Wave 23 #4 E2E tests: Front-End Shell UX Polish across `char_select_movie`,
//! `load_character_movie`, `loading_screen`, `pause_movie`, and `startup_intro`.
//!
//! All synthetic fixtures only (`AGENTS.md` rule 9). Host timings/sliders are `UNVERIFIED`.
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::collections::BTreeSet;
use std::path::PathBuf;

use ow_host::char_select_movie::{
    CHAR_SELECT_TURNTABLE_KEY_IMPULSE_DEG_PER_SEC, CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC,
    CharSelectTurntable, CharacterSelectState, StarterArchetypeCard, all_starter_archetype_cards,
    starter_archetype_card,
};
use ow_host::load_character_movie::{
    DeleteConfirmOutcome, DeleteConfirmState, LoadCharacterEntry, LoadCharacterStrings,
    SaveSlotHealthBadge,
};
use ow_host::loading_screen::{
    ChapterScopedHintDeck, FirstHourHintStage, LOADING_DIORAMA_BASE_YAW_DEG,
    LOADING_DIORAMA_MAX_SPEED_DEG_PER_SEC, LoadingDioramaTurntable, is_sanctuary_hint,
    scoped_hints_for_map_and_progress, scoped_hints_for_stage,
};
use ow_host::pause_movie::{
    ACCESSIBILITY_CAMERA_SHAKE_DEFAULT, ACCESSIBILITY_CAMERA_SHAKE_MAX,
    ACCESSIBILITY_CAMERA_SHAKE_MIN, ACCESSIBILITY_FOV_DEFAULT_DEG, ACCESSIBILITY_FOV_MAX_DEG,
    ACCESSIBILITY_FOV_MIN_DEG, AUDIO_SLIDER_MAX, AudioMixerChannel, AudioMixerSliders,
    GameplayAccessibilityOptions, HostUserOptions, VaultHunterClass, linear_gain_from_slider,
};
use ow_host::startup_intro::{
    INTRO_SKIP_HOLD_DURATION_SEC, IntroSkipHoldOutcome, IntroSkipHoldRing,
};
use ow_save::bl2_sav::{Bl2SavSummary, CharacterClass};
use ow_save::model::PlayerSaveGame;

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn wave23_all_new_shell_types_are_send_and_sync() {
    assert_send_sync::<CharSelectTurntable>();
    assert_send_sync::<StarterArchetypeCard>();
    assert_send_sync::<SaveSlotHealthBadge>();
    assert_send_sync::<DeleteConfirmOutcome>();
    assert_send_sync::<DeleteConfirmState>();
    assert_send_sync::<LoadingDioramaTurntable>();
    assert_send_sync::<FirstHourHintStage>();
    assert_send_sync::<ChapterScopedHintDeck>();
    assert_send_sync::<AudioMixerChannel>();
    assert_send_sync::<AudioMixerSliders>();
    assert_send_sync::<GameplayAccessibilityOptions>();
    assert_send_sync::<IntroSkipHoldOutcome>();
    assert_send_sync::<IntroSkipHoldRing>();
}

#[test]
fn char_select_turntable_key_impulse_inertia_wrap_and_drag() {
    let mut tt = CharSelectTurntable::new();
    assert_eq!(tt.yaw_deg(), 0.0);
    assert!(!tt.is_moving());
    assert!(!tt.is_dragging());

    // [Q] rotates counter-clockwise and wraps cleanly into [0, 360).
    tt.on_key_rotate_left();
    assert!(tt.is_moving());
    assert!(tt.angular_velocity_deg_per_sec() < 0.0);
    let yaw_after_q = tt.step(1.0 / 60.0);
    assert!(yaw_after_q > 300.0 && yaw_after_q < 360.0, "yaw={yaw_after_q}");

    // Coasting decays smoothly to rest without oscillating or diverging.
    for _ in 0..240 {
        let y = tt.step(1.0 / 60.0);
        assert!(y.is_finite() && (0.0..360.0).contains(&y));
    }
    assert!(!tt.is_moving());
    assert_eq!(tt.angular_velocity_deg_per_sec(), 0.0);

    // [E] rotates clockwise and clamps speed at the max angular velocity.
    for _ in 0..10 {
        tt.on_key_rotate_right();
    }
    assert_eq!(
        tt.angular_velocity_deg_per_sec(),
        CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC
    );
    let mut st = CharacterSelectState::synthetic_default();
    tt.step(0.05);
    tt.apply_to_state(&mut st);
    assert_eq!(st.turntable_yaw_offset_deg, tt.yaw_deg());

    // Mouse drag sets immediate yaw, freezes inertia during drag, and coasts after release.
    tt.reset();
    tt.begin_drag();
    assert!(tt.is_dragging());
    assert_eq!(tt.angular_velocity_deg_per_sec(), 0.0);
    tt.drag_delta_px(100.0, 0.05);
    let dragged_yaw = tt.yaw_deg();
    assert!(dragged_yaw > 0.0 && dragged_yaw < 360.0);
    assert_eq!(tt.step(0.05), dragged_yaw, "drag holds steady until release");
    tt.end_drag();
    assert!(!tt.is_dragging());
    let coast_yaw = tt.step(0.05);
    assert_ne!(coast_yaw, dragged_yaw, "release should carry angular inertia");

    // NaN / Inf / zero / negative dt safety.
    let before = tt.yaw_deg();
    tt.set_yaw_deg(f32::NAN);
    tt.set_yaw_deg(f32::INFINITY);
    tt.set_yaw_deg(f32::NEG_INFINITY);
    tt.apply_impulse(f32::NAN);
    tt.apply_impulse(f32::INFINITY);
    tt.drag_delta_px(f32::NAN, 0.016);
    tt.drag_delta_px(25.0, f32::NAN);
    assert_eq!(tt.step(0.0), tt.yaw_deg());
    assert_eq!(tt.step(-0.5), tt.yaw_deg());
    assert_eq!(tt.step(f32::NAN), tt.yaw_deg());
    assert_eq!(tt.step(f32::INFINITY), tt.yaw_deg());
    assert!(tt.yaw_deg().is_finite() && before.is_finite());

    // Sanity check impulse constant is positive and finite.
    assert!(
        CHAR_SELECT_TURNTABLE_KEY_IMPULSE_DEG_PER_SEC.is_finite()
            && CHAR_SELECT_TURNTABLE_KEY_IMPULSE_DEG_PER_SEC > 0.0
    );
}

#[test]
fn char_select_starter_archetype_cards_cover_all_six_classes() {
    let cards = all_starter_archetype_cards();
    assert_eq!(cards.len(), 6);
    let mut lines = BTreeSet::new();
    for card in cards {
        assert!(!card.display_name.trim().is_empty());
        assert!(!card.class_title.trim().is_empty());
        assert!(!card.archetype_tag.trim().is_empty());
        assert!(!card.action_skill_name.trim().is_empty());
        assert!(!card.role_summary.trim().is_empty());
        assert!((1..=3).contains(&card.difficulty_rating));
        for tree in card.starter_trees {
            assert!(!tree.trim().is_empty());
        }
        assert!(lines.insert(card.summary_line()));
    }
    let maya = starter_archetype_card(VaultHunterClass::Siren);
    assert_eq!(maya.display_name, "Maya");
    assert_eq!(maya.action_skill_name, "Phaselock");
}

#[test]
fn load_character_health_badges_and_two_step_delete_guard() {
    let strings = LoadCharacterStrings::default();
    let mut save = PlayerSaveGame::new(1);
    save.character.character_class = "GD_Siren.Character.CharClass_Siren".to_string();
    save.character.character_name = "SynthMaya".to_string();
    save.character.level = 9;

    let clean_entry =
        LoadCharacterEntry::from_owsv(PathBuf::from("slot_1.owsv"), Some(1), save.clone(), true);
    let recovered_entry = LoadCharacterEntry::from_owsv(
        PathBuf::from("slot_2.recovered.owsv"),
        Some(2),
        save,
        false,
    );
    let mut summary = Bl2SavSummary::default();
    summary.character_name = "ImportedAxton".to_string();
    summary.character_class = CharacterClass::Soldier;
    summary.exp_level = 12;
    summary.save_game_id = 3;
    let imported_entry =
        LoadCharacterEntry::from_bl2_sav(PathBuf::from("Save0003.sav"), summary, false);
    let create_new_entry = LoadCharacterEntry::create_new(VaultHunterClass::Siren, &strings);

    assert_eq!(
        SaveSlotHealthBadge::from_entry(&clean_entry),
        Some(SaveSlotHealthBadge::Clean)
    );
    assert_eq!(
        SaveSlotHealthBadge::from_entry(&recovered_entry),
        Some(SaveSlotHealthBadge::RecoveredFromBackup)
    );
    assert_eq!(
        SaveSlotHealthBadge::from_entry(&imported_entry),
        Some(SaveSlotHealthBadge::ImportedBl2Sav)
    );
    assert_eq!(SaveSlotHealthBadge::from_entry(&create_new_entry), None);
    assert!(SaveSlotHealthBadge::RecoveredFromBackup.is_warning());
    assert!(!SaveSlotHealthBadge::Clean.is_warning());
    assert!(SaveSlotHealthBadge::ImportedBl2Sav.is_external_import());

    // 2-step delete state machine protects against stray key presses.
    let mut del = DeleteConfirmState::new();
    assert!(!del.is_open());
    assert_eq!(del.step_number(), 0);
    assert_eq!(del.cancel(), DeleteConfirmOutcome::Pending);
    assert_eq!(del.confirm_step(), DeleteConfirmOutcome::Pending);

    // CreateNew rows cannot be armed for deletion.
    assert!(!del.request_delete_entry(3, &create_new_entry));
    assert!(!del.is_open());

    // Step 1 arms without deleting; cancelling returns cleanly to Idle.
    assert!(del.request_delete_entry(0, &clean_entry));
    assert!(del.is_open());
    assert!(!del.is_final_step());
    assert_eq!(del.step_number(), 1);
    assert_eq!(del.target_index(), Some(0));
    assert_eq!(del.target_badge(), Some(SaveSlotHealthBadge::Clean));
    assert!(del.prompt_label().unwrap().contains("Step 1/2"));
    assert_eq!(del.cancel(), DeleteConfirmOutcome::Cancelled);
    assert!(!del.is_open());

    // Full 2-step delete requires TWO explicit confirmations.
    assert!(del.request_delete_entry(1, &recovered_entry));
    assert_eq!(del.confirm_step(), DeleteConfirmOutcome::Pending);
    assert!(del.is_final_step());
    assert_eq!(del.step_number(), 2);
    assert!(del.prompt_label().unwrap().contains("Step 2/2"));
    assert_eq!(
        del.confirm_step(),
        DeleteConfirmOutcome::ConfirmedDelete { entry_index: 1 }
    );
    assert!(!del.is_open());

    // Selection change auto-cancels and prevents deleting the wrong slot.
    assert!(del.request_delete_entry(2, &imported_entry));
    assert_eq!(
        del.confirm_with_index(0),
        DeleteConfirmOutcome::Cancelled
    );
    assert!(!del.is_open());

    assert!(del.request_delete_entry(2, &imported_entry));
    assert!(del.on_selection_changed(1));
    assert!(!del.is_open());
}

#[test]
fn loading_diorama_turntable_and_chapter_scoped_hints() {
    let mut diorama = LoadingDioramaTurntable::new();
    assert_eq!(diorama.yaw_deg(), LOADING_DIORAMA_BASE_YAW_DEG);
    let (y1, p1) = diorama.step(0.1);
    assert!(y1 > LOADING_DIORAMA_BASE_YAW_DEG);
    assert!(y1.is_finite() && (0.0..360.0).contains(&y1));
    assert!(p1.is_finite() && (-45.0..=45.0).contains(&p1));

    // Pause stops automatic advancement.
    diorama.set_paused(true);
    let (y_paused, p_paused) = diorama.step(0.25);
    assert_eq!((y_paused, p_paused), (y1, p1));
    diorama.set_paused(false);

    // Speed clamps and non-finite inputs are ignored.
    diorama.set_speed_deg_per_sec(9_999.0);
    assert_eq!(
        diorama.speed_deg_per_sec(),
        LOADING_DIORAMA_MAX_SPEED_DEG_PER_SEC
    );
    diorama.set_speed_deg_per_sec(f32::NAN);
    diorama.rotate_by_deg(f32::INFINITY);
    let cur = (diorama.yaw_deg(), diorama.pitch_deg());
    assert_eq!(diorama.step(0.0), cur);
    assert_eq!(diorama.step(-1.0), cur);
    assert_eq!(diorama.step(f32::NAN), cur);
    assert_eq!(diorama.step(f32::INFINITY), cur);

    // Chapter-scoped hints MUST NEVER leak Sanctuary hints before reaching Sanctuary.
    for early in [
        FirstHourHintStage::GlacialIntro,
        FirstHourHintStage::SouthernShelf,
        FirstHourHintStage::ThreeHorns,
    ] {
        assert!(!early.allows_sanctuary_hints());
        let stage_hints = scoped_hints_for_stage(early);
        assert!(!stage_hints.is_empty());
        assert!(
            stage_hints.iter().all(|h| !is_sanctuary_hint(h)),
            "Sanctuary hint leaked at stage {early:?}"
        );

        // Even requesting Sanctuary_P while still at an earlier reached stage must stay gated.
        let gated_hints = scoped_hints_for_map_and_progress("Sanctuary_P", early);
        assert!(
            gated_hints.iter().all(|h| !is_sanctuary_hint(h)),
            "Sanctuary hint leaked for Sanctuary_P while reached={early:?}"
        );
    }

    assert!(FirstHourHintStage::Sanctuary.allows_sanctuary_hints());
    let sanc_hints = scoped_hints_for_stage(FirstHourHintStage::Sanctuary);
    assert!(sanc_hints.iter().any(|h| is_sanctuary_hint(h)));

    // Deck cycles cleanly without back-to-back repeats and updates on stage promotion.
    let mut deck =
        ChapterScopedHintDeck::for_map_and_progress("Sanctuary_P", FirstHourHintStage::GlacialIntro, 42);
    assert_eq!(deck.stage(), FirstHourHintStage::GlacialIntro);
    let n = deck.total_hints();
    let mut seen = BTreeSet::new();
    for _ in 0..n {
        let h = deck.next_hint();
        assert!(!is_sanctuary_hint(h));
        assert!(seen.insert(h));
    }
    assert_eq!(deck.remaining_in_cycle(), 0);
    let wrap_hint = deck.next_hint();
    assert_eq!(deck.cycle(), 1);
    assert!(!is_sanctuary_hint(wrap_hint));

    deck.set_stage(FirstHourHintStage::Sanctuary);
    assert_eq!(deck.stage(), FirstHourHintStage::Sanctuary);
    assert!(deck.total_hints() > n);
    let mut found_sanctuary = false;
    for _ in 0..deck.total_hints() {
        if is_sanctuary_hint(deck.next_hint()) {
            found_sanctuary = true;
        }
    }
    assert!(found_sanctuary);
}

#[test]
fn pause_audio_mixer_sliders_and_accessibility_options() {
    assert_eq!(linear_gain_from_slider(0), 0.0);
    assert_eq!(linear_gain_from_slider(50), 0.5);
    assert_eq!(linear_gain_from_slider(100), 1.0);
    assert_eq!(linear_gain_from_slider(250), 1.0);

    let mut sliders = AudioMixerSliders::new(150, 80, 60, 40);
    assert_eq!(sliders.master(), AUDIO_SLIDER_MAX);
    assert_eq!(sliders.music(), 80);
    assert_eq!(sliders.sfx(), 60);
    assert_eq!(sliders.dialogue(), 40);

    sliders.set(AudioMixerChannel::Master, 50);
    sliders.adjust(AudioMixerChannel::Music, 50);
    sliders.adjust(AudioMixerChannel::Sfx, -100);
    assert_eq!(sliders.master(), 50);
    assert_eq!(sliders.music(), 100);
    assert_eq!(sliders.sfx(), 0);
    assert!((sliders.effective_gain(AudioMixerChannel::Music) - 0.5).abs() < 1e-6);
    assert_eq!(sliders.effective_gain(AudioMixerChannel::Sfx), 0.0);
    assert!((sliders.effective_gain(AudioMixerChannel::Dialogue) - 0.2).abs() < 1e-6);
    assert!(sliders.all_gains().iter().all(|g| g.is_finite() && (0.0..=1.0).contains(g)));
    assert!(sliders.effective_gains().iter().all(|g| g.is_finite() && (0.0..=1.0).contains(g)));

    // Round-trip through HostUserOptions including non-finite float safety.
    let mut opts = HostUserOptions::default();
    opts.master_volume = f32::NAN;
    opts.music_volume = f32::INFINITY;
    opts.sfx_volume = -5.0;
    opts.voice_volume = 5.0;
    let recovered = AudioMixerSliders::from_host_options(&opts);
    assert_eq!(recovered.master(), AudioMixerSliders::default().master());
    assert_eq!(recovered.music(), AudioMixerSliders::default().music());
    assert_eq!(recovered.sfx(), 0);
    assert_eq!(recovered.dialogue(), 100);

    sliders.apply_to_host_options(&mut opts);
    assert!((opts.master_volume - 0.5).abs() < 1e-6);
    assert!((opts.music_volume - 1.0).abs() < 1e-6);
    assert_eq!(opts.sfx_volume, 0.0);
    assert!((opts.voice_volume - 0.4).abs() < 1e-6);

    // Accessibility FOV & camera shake clamps + NaN/Inf safety.
    let mut acc = GameplayAccessibilityOptions::new(200.0, -3.0, false);
    assert_eq!(acc.fov_deg, ACCESSIBILITY_FOV_MAX_DEG);
    assert_eq!(acc.camera_shake_scale, ACCESSIBILITY_CAMERA_SHAKE_MIN);
    assert!(!acc.subtitles_enabled);

    acc.set_fov_deg(12.0);
    assert_eq!(acc.fov_deg, ACCESSIBILITY_FOV_MIN_DEG);
    acc.set_fov_deg(f32::NAN);
    assert_eq!(acc.fov_deg, ACCESSIBILITY_FOV_DEFAULT_DEG);
    acc.adjust_fov_deg(f32::INFINITY);
    assert_eq!(acc.fov_deg, ACCESSIBILITY_FOV_DEFAULT_DEG);

    acc.set_camera_shake_scale(5.0);
    assert_eq!(acc.camera_shake_scale, ACCESSIBILITY_CAMERA_SHAKE_MAX);
    acc.set_camera_shake_scale(f32::NEG_INFINITY);
    assert_eq!(acc.camera_shake_scale, ACCESSIBILITY_CAMERA_SHAKE_DEFAULT);
    assert_eq!(acc.scale_shake(f32::NAN), 0.0);
    assert_eq!(acc.scale_shake(f32::INFINITY), 0.0);
    acc.set_camera_shake_scale(0.25);
    assert!((acc.scale_shake(4.0) - 1.0).abs() < 1e-6);

    acc.apply_to_host_options(&mut opts);
    assert_eq!(opts.fov_deg, acc.fov_deg);
    assert_eq!(opts.subtitles_enabled, acc.subtitles_enabled);
    let back = GameplayAccessibilityOptions::from_host_options(&opts);
    assert_eq!(back.fov_deg, acc.fov_deg);
    assert_eq!(back.subtitles_enabled, acc.subtitles_enabled);
}

#[test]
fn startup_intro_skip_hold_ring_fill_drain_complete_and_safety() {
    let mut ring = IntroSkipHoldRing::with_duration_and_decay(f32::NAN, f32::NEG_INFINITY);
    assert_eq!(ring.hold_duration_sec(), INTRO_SKIP_HOLD_DURATION_SEC);
    assert_eq!(ring.step(0.1), IntroSkipHoldOutcome::Idle);
    assert!(!ring.is_visible());

    // Partial hold fills, then early release drains back to Idle.
    let mut ring = IntroSkipHoldRing::with_duration_and_decay(0.5, 2.0);
    ring.set_holding(true);
    assert_eq!(ring.step(0.2), IntroSkipHoldOutcome::Filling);
    assert!(ring.is_visible());
    assert!((ring.progress() - 0.4).abs() < 1e-5);
    assert!(ring.angle_radians() > 0.0 && ring.angle_radians() < std::f32::consts::TAU);

    // Non-finite / zero / negative dt leave progress intact.
    let p_before = ring.progress();
    assert_eq!(ring.step(0.0), IntroSkipHoldOutcome::Filling);
    assert_eq!(ring.step(-0.2), IntroSkipHoldOutcome::Filling);
    assert_eq!(ring.step(f32::NAN), IntroSkipHoldOutcome::Filling);
    assert_eq!(ring.step(f32::INFINITY), IntroSkipHoldOutcome::Filling);
    assert_eq!(ring.progress(), p_before);

    // Release drains smoothly to zero.
    ring.set_holding(false);
    assert_eq!(ring.step(0.1), IntroSkipHoldOutcome::Draining);
    assert!((ring.progress() - 0.2).abs() < 1e-5);
    assert_eq!(ring.step(0.2), IntroSkipHoldOutcome::Idle);
    assert_eq!(ring.progress(), 0.0);
    assert!(!ring.is_visible());

    // Hold to completion latches Completed until reset.
    ring.set_holding(true);
    assert_eq!(ring.step(0.25), IntroSkipHoldOutcome::Filling);
    assert_eq!(ring.step(0.25), IntroSkipHoldOutcome::Completed);
    assert!(ring.is_completed());
    assert_eq!(ring.progress(), 1.0);
    assert!((ring.angle_radians() - std::f32::consts::TAU).abs() < 1e-5);
    ring.set_holding(false);
    assert_eq!(ring.step(0.25), IntroSkipHoldOutcome::Completed);

    ring.reset();
    assert!(!ring.is_completed());
    assert_eq!(ring.progress(), 0.0);
    assert_eq!(ring.step(0.05), IntroSkipHoldOutcome::Idle);
}
