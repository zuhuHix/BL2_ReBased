// AI-assisted (Antigravity / swarm worker w28-loot-gear-ui).
// Pure-CPU edge-case & zero-panic hardening regression suite for Wave 28B:
// loot_meshes, gear_visuals, inventory_thumbs, inventory_scene, loading_screen,
// load_character_movie, char_select_movie, pause_movie, and startup_intro.

use ow_host::char_select_movie::{CharSelectTurntable, show_all_stage_uv_rect};
use ow_host::gear_visuals::{DeployedSkillKind, GearVisualSpec, build_deployed_skill_render_parts};
use ow_host::inventory_scene::InspectOrbitController;
use ow_host::inventory_thumbs::ThumbLruCache;
use ow_host::load_character_movie::{
    DeleteConfirmOutcome, DeleteConfirmState, SaveSlotHealthBadge,
};
use ow_host::loading_screen::{
    ChapterScopedHintDeck, FirstHourHintStage, LoadingHintDeck, compute_backdrop_framing,
    compute_backdrop_uv_rect, smooth_progress_01, smooth_progress_step,
};
use ow_host::loot::LootPickup3dKind;
use ow_host::loot_meshes::{
    ContainerActorTransform, eval_loot_beam_base_pool_mask, eval_loot_beam_crown_mask,
    eval_loot_beam_spire_mask, pickup_hover_spin_offset,
};
use ow_host::pause_movie::{
    AudioMixerChannel, AudioMixerSliders, GameplayAccessibilityOptions, clamp_option_fov_deg,
    clamp_option_sensitivity, clamp_option_volume, slider_normalized_ratio, step_clamped_slider,
};
use ow_host::startup_intro::{
    IntroSkipHoldOutcome, IntroSkipHoldRing, compute_video_contain_uv_rect,
};

#[test]
fn loot_meshes_non_finite_transforms_hover_and_beam_masks_stay_safe() {
    assert!(ContainerActorTransform::from_pos_yaw([f32::NAN, 0.0, 0.0], 0.0).is_none());
    assert!(ContainerActorTransform::from_pos_yaw([0.0, f32::INFINITY, 0.0], 0.0).is_none());
    assert!(ContainerActorTransform::from_pos_yaw([0.0, 0.0, 0.0], f32::NEG_INFINITY).is_none());
    assert!(ContainerActorTransform::from_pos_yaw([10.0, -20.0, 30.0], 1.25).is_some());

    let spec = GearVisualSpec::default();
    let kind = LootPickup3dKind::StaticPickup {
        spec,
        rarity_color: [1.0, 0.8, 0.2],
    };
    for bad_t in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let off = pickup_hover_spin_offset(&kind, bad_t, 42);
        assert_eq!(off.hover_z_uu, 0.0);
        assert_eq!(off.spin_yaw_deg, 0.0);
    }
    let ok = pickup_hover_spin_offset(&kind, 12.34, 7);
    assert!(ok.hover_z_uu.is_finite() && ok.hover_z_uu >= 0.0);
    assert!(ok.spin_yaw_deg.is_finite() && (0.0..360.0).contains(&ok.spin_yaw_deg));

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 10.0] {
        let c = eval_loot_beam_crown_mask(bad, 0.5, true);
        let s = eval_loot_beam_spire_mask(bad, 0.5);
        let b = eval_loot_beam_base_pool_mask(bad, 0.5);
        assert!(c.is_finite() && (0.0..=1.0).contains(&c));
        assert!(s.is_finite() && (0.0..=1.0).contains(&s));
        assert!(b.is_finite() && (0.0..=1.0).contains(&b));
    }
}

#[test]
fn gear_visuals_deployed_skill_parts_guard_non_finite_inputs() {
    let empty_nan = build_deployed_skill_render_parts(
        DeployedSkillKind::SabreTurret,
        [f32::NAN, 0.0, 0.0],
        0.0,
        0.0,
        1.0,
        0.5,
    );
    assert!(empty_nan.is_empty());

    let parts = build_deployed_skill_render_parts(
        DeployedSkillKind::SabreTurret,
        [100.0, 200.0, 300.0],
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    );
    assert!(!parts.is_empty());
    for part in parts {
        assert!(part.opacity.is_finite() && (0.0..=1.0).contains(&part.opacity));
        assert!(part.world_center.iter().all(|c| c.is_finite()));
    }
}

#[test]
fn inventory_thumbs_lru_cache_is_bounded_and_deterministic() {
    let mut zero_cap = ThumbLruCache::new(0);
    assert_eq!(zero_cap.capacity(), 1);
    assert!(zero_cap.insert(1u32, "a").is_none());
    let evicted = zero_cap.insert(2u32, "b");
    assert_eq!(evicted, Some((1u32, "a")));
    assert_eq!(zero_cap.len(), 1);
    assert_eq!(zero_cap.evictions(), 1);

    let mut cache = ThumbLruCache::new(2);
    assert!(cache.insert(10u32, "ten").is_none());
    assert!(cache.insert(20u32, "twenty").is_none());
    // Overwriting an existing key must not evict another entry.
    assert!(cache.insert(10u32, "ten_updated").is_none());
    assert_eq!(cache.evictions(), 0);
    // 20 is now LRU; inserting 30 evicts 20.
    assert_eq!(cache.insert(30u32, "thirty"), Some((20u32, "twenty")));
    assert_eq!(cache.len(), 2);
}

#[test]
fn inventory_scene_inspect_orbit_rejects_non_finite_inputs() {
    let mut orbit = InspectOrbitController::new()
        .with_auto_turntable(true, f32::NAN, f32::INFINITY)
        .with_damping(f32::NEG_INFINITY, f32::NAN);
    assert!(orbit.is_finite());

    assert!(!orbit.apply_drag_delta(f32::NAN, 1.0, 0.016));
    assert!(!orbit.apply_drag_delta(1.0, f32::INFINITY, 0.016));
    assert!(!orbit.apply_drag_delta(1.0, 1.0, -0.1));
    assert!(!orbit.apply_impulse(f32::NAN, 0.0));
    assert!(!orbit.apply_zoom_delta(f32::INFINITY));
    assert!(!orbit.set_angles_immediate(f32::NAN, 0.0));
    assert!(!orbit.set_zoom_immediate(f32::NEG_INFINITY));
    assert!(!orbit.step(f32::NAN));
    assert!(!orbit.step(0.0));
    assert!(!orbit.step(-1.0));
    assert!(orbit.is_finite());

    assert!(orbit.apply_drag_delta(45.0, -10.0, 0.016));
    assert!(orbit.apply_zoom_delta(0.5));
    assert!(orbit.step(0.016));
    assert!(orbit.is_finite());
    let vp = orbit.view_params([f32::NAN, f32::INFINITY]);
    assert!(vp.yaw_deg.is_finite() && vp.pitch_deg.is_finite() && vp.zoom.is_finite());
}

#[test]
fn loading_screen_uv_progress_and_hint_decks_stay_bounded_and_finite() {
    let uv_zero = compute_backdrop_uv_rect((0, 0), f32::NAN);
    assert_eq!(uv_zero, [0.0, 0.0, 1.0, 1.0]);
    assert!(compute_backdrop_framing((0, 720), (1920, 1080)).is_none());
    let uv_bad_aspect = compute_backdrop_uv_rect((1280, 720), f32::INFINITY);
    assert!(uv_bad_aspect.iter().all(|v| v.is_finite()));

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let p0 = smooth_progress_step(bad, bad, bad);
        let p1 = smooth_progress_01(bad, bad, bad);
        assert!(p0.is_finite() && (0.0..=1.0).contains(&p0));
        assert!(p1.is_finite() && (0.0..=1.0).contains(&p1));
    }
    // Monotonic progress never slides backward.
    assert_eq!(smooth_progress_01(0.75, 0.25, 0.016), 0.75);

    let mut deck = LoadingHintDeck::for_map("Sanctuary_P", 123);
    let total = deck.total_hints();
    assert!(total > 0);
    let mut prev = "";
    for _ in 0..(total * 2) {
        let h = deck.next_hint();
        assert!(!h.is_empty());
        if total > 1 {
            assert_ne!(h, prev);
        }
        prev = h;
    }

    let mut chapter = ChapterScopedHintDeck::for_stage(FirstHourHintStage::GlacialIntro, 7);
    let first_count = chapter.total_hints();
    assert!(first_count > 0);
    chapter.set_stage(FirstHourHintStage::Sanctuary);
    assert!(chapter.total_hints() >= first_count);
    assert_eq!(chapter.cycle(), 0);
}

#[test]
fn load_character_delete_confirm_guards_wrong_index_and_cancels() {
    let mut state = DeleteConfirmState::default();
    assert!(!state.is_open());
    assert!(state.request_delete_slot(2, "Synthetic", "Siren", 0, SaveSlotHealthBadge::Clean));
    // Cannot arm a second slot while already armed.
    assert!(!state.request_delete_slot(3, "Other", "Soldier", 5, SaveSlotHealthBadge::Clean));
    // Selection move away cancels safely.
    assert!(state.on_selection_changed(3));
    assert!(!state.is_open());

    assert!(state.request_delete_slot(1, "Maya", "Siren", 12, SaveSlotHealthBadge::Clean));
    assert_eq!(state.confirm_with_index(1), DeleteConfirmOutcome::Pending);
    // Mismatched final confirm index cancels instead of deleting the wrong slot.
    assert_eq!(
        state.confirm_with_index(4),
        DeleteConfirmOutcome::Cancelled
    );
    assert!(!state.is_open());

    assert!(state.request_delete_slot(1, "Maya", "Siren", 12, SaveSlotHealthBadge::Clean));
    assert_eq!(state.confirm_with_index(1), DeleteConfirmOutcome::Pending);
    assert_eq!(
        state.confirm_with_index(1),
        DeleteConfirmOutcome::ConfirmedDelete { entry_index: 1 }
    );
    assert!(!state.is_open());
}

#[test]
fn char_select_uv_rect_and_turntable_guard_non_finite_inputs() {
    let uv = show_all_stage_uv_rect((0, 0), (f32::NAN, f32::INFINITY));
    assert!(uv.iter().all(|v| v.is_finite()));

    let mut tt = CharSelectTurntable::with_yaw_deg(f32::NAN);
    assert_eq!(tt.yaw_deg(), 0.0);
    tt.set_yaw_deg(f32::INFINITY);
    assert_eq!(tt.yaw_deg(), 0.0);
    tt.apply_impulse(f32::NAN);
    tt.apply_impulse(f32::NEG_INFINITY);
    assert!(!tt.is_moving());
    tt.set_yaw_deg(-45.0);
    assert!((tt.yaw_deg() - 315.0).abs() < 1e-4);
}

#[test]
fn pause_movie_sliders_mixer_and_accessibility_guard_extremes() {
    assert_eq!(clamp_option_fov_deg(f32::NAN), 90.0);
    assert_eq!(clamp_option_fov_deg(f32::INFINITY), 110.0);
    assert_eq!(clamp_option_fov_deg(f32::NEG_INFINITY), 70.0);
    assert!(clamp_option_sensitivity(f32::NAN).is_finite());
    assert_eq!(clamp_option_volume(f32::INFINITY), 1.0);
    assert_eq!(clamp_option_volume(f32::NEG_INFINITY), 0.0);

    // Inverted range or non-positive step returns safe values without panicking.
    assert_eq!(step_clamped_slider(5.0, 1, 0.5, 10.0, 2.0, 5.0), 0.0);
    assert_eq!(step_clamped_slider(f32::NAN, 0, f32::NAN, 0.0, 10.0, 5.0), 5.0);
    assert_eq!(slider_normalized_ratio(5.0, 10.0, 10.0, 5.0), 0.0);
    assert_eq!(slider_normalized_ratio(f32::NAN, 0.0, 1.0, 0.5), 0.5);

    let mut mixer = AudioMixerSliders::new(255, 255, 255, 255);
    assert_eq!(mixer.master(), 100);
    mixer.adjust(AudioMixerChannel::Music, i16::MIN);
    assert_eq!(mixer.music(), 0);
    mixer.adjust(AudioMixerChannel::Sfx, i16::MAX);
    assert_eq!(mixer.sfx(), 100);
    assert!(mixer.effective_gains().iter().all(|g| g.is_finite() && (0.0..=1.0).contains(g)));

    let mut access = GameplayAccessibilityOptions::new(f32::NAN, f32::INFINITY, true);
    assert!(access.fov_deg.is_finite() && (70.0..=110.0).contains(&access.fov_deg));
    assert!(
        access.camera_shake_scale.is_finite()
            && (0.0..=1.0).contains(&access.camera_shake_scale)
    );
    access.adjust_fov_deg(f32::NAN);
    access.adjust_camera_shake_scale(f32::INFINITY);
    assert_eq!(access.scale_shake(f32::NAN), 0.0);
    assert_eq!(access.scale_shake(f32::INFINITY), 0.0);
}

#[test]
fn startup_intro_hold_ring_and_contain_uv_guard_non_finite_and_zero_sizes() {
    let uv = compute_video_contain_uv_rect((0, 0), (0, 0));
    assert_eq!(uv, [0.0, 0.0, 1.0, 1.0]);

    let mut ring = IntroSkipHoldRing::with_duration_and_decay(f32::NAN, f32::NEG_INFINITY);
    assert_eq!(ring.step(f32::NAN), IntroSkipHoldOutcome::Idle);
    ring.set_holding(true);
    assert_eq!(ring.step(f32::INFINITY), IntroSkipHoldOutcome::Filling);
    assert_eq!(ring.step(-5.0), IntroSkipHoldOutcome::Filling);
    // Clamped max dt per step fills cleanly across several steps to completion.
    let mut completed = false;
    for _ in 0..40 {
        if ring.step(100.0) == IntroSkipHoldOutcome::Completed {
            completed = true;
            break;
        }
    }
    assert!(completed);
    ring.reset();
    assert_eq!(ring.step(0.0), IntroSkipHoldOutcome::Idle);
}
