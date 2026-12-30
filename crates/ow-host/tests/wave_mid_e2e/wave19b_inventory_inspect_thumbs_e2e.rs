//! Wave 19B E2E tests for 3D Weapon Inspect focus presets, 8-tier rarity rim-light studio backdrop,
//! inventory thumbnail elemental/rarity/manufacturer corner badges, and bounded LRU cache safety.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). All host tuning values verified here are
//! synthetic and **UNVERIFIED** in the running game (`AGENTS.md` rule 7).

use ow_host::inventory_scene::{
    INSPECT_DOUBLE_CLICK_RESET_WINDOW_SEC, InspectFocusPreset, InspectOrbitController,
    InspectPresetPose, InspectPresetRig, InspectRimLight, inspect_rarity_rim_light,
    inspect_rarity_rim_lights_all,
};
use ow_host::inventory_thumbs::{
    BoundedThumbCacheGuard, MAX_THUMB_BUDGET_BYTES, MAX_THUMB_CACHE_CAPACITY, MAX_THUMB_DIM_PX,
    ThumbAdmissionResult, ThumbBadgeCorner, ThumbBadgeOverlay, ThumbCornerBadge, ThumbElementBadge,
    ThumbManufacturerBadge, clamp_thumb_cache_capacity, estimate_thumb_rgba_bytes,
    safe_contain_fit_rect, sanitize_thumb_dims,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn new_wave19b_types_are_send_and_sync() {
    assert_send_sync::<InspectFocusPreset>();
    assert_send_sync::<InspectPresetPose>();
    assert_send_sync::<InspectPresetRig>();
    assert_send_sync::<InspectRimLight>();
    assert_send_sync::<ThumbBadgeCorner>();
    assert_send_sync::<ThumbElementBadge>();
    assert_send_sync::<ThumbManufacturerBadge>();
    assert_send_sync::<ThumbCornerBadge>();
    assert_send_sync::<ThumbBadgeOverlay>();
    assert_send_sync::<ThumbAdmissionResult<u64>>();
    assert_send_sync::<BoundedThumbCacheGuard<u64>>();
}

#[test]
fn inspect_focus_presets_cycle_and_have_finite_unique_poses() {
    let mut cur = InspectFocusPreset::FullWeapon;
    for expected in InspectFocusPreset::ALL {
        assert_eq!(cur, expected);
        let pose = cur.target_pose();
        assert!(pose.is_finite(), "preset {expected:?} pose must be finite");
        assert!(!cur.label().is_empty());
        let vp = pose.to_view_params();
        assert!(vp.yaw_deg.is_finite());
        assert!(vp.pitch_deg.is_finite());
        assert!(vp.zoom.is_finite());
        cur = cur.next();
    }
    assert_eq!(cur, InspectFocusPreset::FullWeapon);

    for expected in InspectFocusPreset::ALL.into_iter().rev() {
        cur = cur.prev();
        assert_eq!(cur, expected);
    }

    for i in 0..InspectFocusPreset::ALL.len() {
        for j in (i + 1)..InspectFocusPreset::ALL.len() {
            assert_ne!(
                InspectFocusPreset::ALL[i].target_pose(),
                InspectFocusPreset::ALL[j].target_pose(),
                "presets must have distinct target poses"
            );
        }
    }
}

#[test]
fn inspect_preset_rig_lerps_frame_rate_independently_and_guards_nan_dt() {
    let mut rig_60hz = InspectPresetRig::new().with_lerp_rate(8.0);
    let mut rig_15hz = InspectPresetRig::new().with_lerp_rate(8.0);

    rig_60hz.select_preset(InspectFocusPreset::BarrelAndMuzzle);
    rig_15hz.select_preset(InspectFocusPreset::BarrelAndMuzzle);
    assert!(rig_60hz.is_transitioning());

    // Reject NaN, +/-inf, zero, and negative dt without mutating state.
    let before = rig_60hz.current_pose();
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.016] {
        assert!(!rig_60hz.step(bad_dt));
        assert_eq!(rig_60hz.current_pose(), before);
    }

    // Advance both rigs by exactly 0.2s at different frame rates.
    for _ in 0..12 {
        assert!(rig_60hz.step(1.0 / 60.0));
    }
    for _ in 0..3 {
        assert!(rig_15hz.step(1.0 / 15.0));
    }

    let p60 = rig_60hz.current_pose();
    let p15 = rig_15hz.current_pose();
    assert!(p60.is_finite() && p15.is_finite());
    assert!((p60.yaw_deg - p15.yaw_deg).abs() < 0.05);
    assert!((p60.pitch_deg - p15.pitch_deg).abs() < 0.05);
    assert!((p60.zoom - p15.zoom).abs() < 0.02);

    // Run until fully settled.
    for _ in 0..120 {
        rig_60hz.step(1.0 / 60.0);
    }
    assert!(!rig_60hz.is_transitioning());
    assert_eq!(
        rig_60hz.current_pose(),
        InspectFocusPreset::BarrelAndMuzzle.target_pose()
    );
}

#[test]
fn inspect_preset_rig_uses_shortest_arc_yaw_and_double_click_or_key_reset() {
    let mut rig = InspectPresetRig::new().with_lerp_rate(12.0);
    rig.select_preset_immediate(InspectFocusPreset::ScopeAndReceiver);
    assert_eq!(rig.current_pose().yaw_deg, 348.0);

    // Invalid click timestamps are ignored.
    assert!(!rig.register_click(f64::NAN));
    assert!(!rig.register_click(f64::INFINITY));
    assert!(!rig.register_click(-1.0));

    // Single click arms double-click window; second click inside window triggers reset to FullWeapon.
    assert!(!rig.register_click(1.0));
    assert!(rig.register_click(1.0 + f64::from(INSPECT_DOUBLE_CLICK_RESET_WINDOW_SEC) * 0.5));
    assert_eq!(rig.active_preset(), InspectFocusPreset::FullWeapon);
    assert!(rig.is_transitioning());

    // First step from 348 -> 0 must wrap forward through 350..360 -> 0 (not backwards through 300).
    assert!(rig.step(1.0 / 60.0));
    let yaw = rig.current_pose().yaw_deg;
    assert!(yaw > 348.0 || yaw < 1.0, "expected shortest arc wrap, got {yaw}");

    // Sync into orbit controller cleanly.
    let mut orbit = InspectOrbitController::new();
    rig.apply_to_orbit(&mut orbit);
    assert!(orbit.is_finite());

    // Slow clicks outside window do not trigger reset.
    rig.select_preset_immediate(InspectFocusPreset::GripAndStock);
    assert!(!rig.register_click(10.0));
    assert!(!rig.register_click(10.0 + f64::from(INSPECT_DOUBLE_CLICK_RESET_WINDOW_SEC) + 0.1));
    assert_eq!(rig.active_preset(), InspectFocusPreset::GripAndStock);

    // Key reset always works.
    assert!(rig.on_reset_key());
    assert_eq!(rig.active_preset(), InspectFocusPreset::FullWeapon);
    assert!(rig.is_transitioning());
}

#[test]
fn inspect_rarity_rim_lights_cover_all_8_distinct_tiers_and_aliases() {
    let all = inspect_rarity_rim_lights_all();
    assert_eq!(all.len(), 8);

    let expected_labels = [
        "Common",
        "Uncommon",
        "Rare",
        "Epic",
        "E-Tech",
        "Seraph",
        "Legendary",
        "Pearlescent",
    ];
    for (rim, label) in all.iter().zip(expected_labels.iter()) {
        assert_eq!(rim.rarity_label, *label);
        assert!(rim.is_finite());
        let rgba = rim.rim_rgba();
        assert_eq!(rgba[3], rim.intensity);
    }

    for i in 0..all.len() {
        for j in (i + 1)..all.len() {
            assert_ne!(
                all[i].color, all[j].color,
                "{} and {} must have distinct rim colors",
                all[i].rarity_label, all[j].rarity_label
            );
            assert_ne!(
                all[i].intensity, all[j].intensity,
                "{} and {} must have distinct rim intensities",
                all[i].rarity_label, all[j].rarity_label
            );
        }
    }

    // Alias, whitespace, prefix, and unknown fallback checks.
    assert_eq!(
        inspect_rarity_rim_light("  RARITY_legendary  ").rarity_label,
        "Legendary"
    );
    assert_eq!(inspect_rarity_rim_light("orange").rarity_label, "Legendary");
    assert_eq!(inspect_rarity_rim_light("magenta").rarity_label, "E-Tech");
    assert_eq!(inspect_rarity_rim_light("pink").rarity_label, "Seraph");
    assert_eq!(inspect_rarity_rim_light("cyan").rarity_label, "Pearlescent");
    assert_eq!(inspect_rarity_rim_light("purple").rarity_label, "Epic");
    assert_eq!(inspect_rarity_rim_light("blue").rarity_label, "Rare");
    assert_eq!(inspect_rarity_rim_light("green").rarity_label, "Uncommon");
    assert_eq!(inspect_rarity_rim_light("white").rarity_label, "Common");
    assert_eq!(inspect_rarity_rim_light("unknown_tier").rarity_label, "Common");
}

#[test]
fn thumbnail_badge_overlay_descriptors_and_guards() {
    for el in ThumbElementBadge::ALL {
        assert_eq!(ThumbElementBadge::from_name(el.label()), el);
        if el.is_visible() {
            assert!(!el.short_tag().is_empty());
            assert!(el.color_rgba()[3] > 0.0);
        } else {
            assert_eq!(el.color_rgba()[3], 0.0);
        }
    }
    assert_eq!(
        ThumbElementBadge::from_name("fire"),
        ThumbElementBadge::Incendiary
    );
    assert_eq!(
        ThumbElementBadge::from_name("electric"),
        ThumbElementBadge::Shock
    );
    assert_eq!(
        ThumbElementBadge::from_name("acid"),
        ThumbElementBadge::Corrosive
    );

    for mfg in ThumbManufacturerBadge::ALL {
        assert_eq!(ThumbManufacturerBadge::from_name(mfg.label()), mfg);
        if mfg.is_visible() {
            assert!(!mfg.short_tag().is_empty());
            assert!(mfg.accent_rgba()[3] > 0.0);
        } else {
            assert_eq!(mfg.accent_rgba()[3], 0.0);
        }
    }

    let cell = [10.0, 20.0, 266.0, 132.0];
    let overlay = ThumbBadgeOverlay::build(cell, "Seraph", "Corrosive", "Maliwan");
    assert!(overlay.is_some());
    let overlay = overlay.unwrap_or_else(|| unreachable!());
    assert!(overlay.is_finite());
    assert_eq!(overlay.active_count(), 3);
    assert_eq!(overlay.rarity_label, "Seraph");
    assert_eq!(overlay.element, ThumbElementBadge::Corrosive);
    assert_eq!(overlay.manufacturer, ThumbManufacturerBadge::Maliwan);

    for corner in overlay.corners.into_iter().flatten() {
        assert!(corner.is_valid());
        assert!(corner.rect_px[0] >= cell[0] && corner.rect_px[2] <= cell[2]);
        assert!(corner.rect_px[1] >= cell[1] && corner.rect_px[3] <= cell[3]);
    }

    // Non-elemental unknown manufacturer only keeps rarity pip.
    let minimal = ThumbBadgeOverlay::build(cell, "Common", "none", "unknown");
    assert!(minimal.is_some());
    let minimal = minimal.unwrap_or_else(|| unreachable!());
    assert_eq!(minimal.active_count(), 1);

    // NaN / Inf / zero-area cells are rejected cleanly.
    assert!(ThumbBadgeOverlay::build([f32::NAN, 0.0, 100.0, 100.0], "Rare", "Shock", "Dahl").is_none());
    assert!(ThumbBadgeOverlay::build([0.0, 0.0, f32::INFINITY, 100.0], "Rare", "Shock", "Dahl").is_none());
    assert!(ThumbBadgeOverlay::build([10.0, 10.0, 10.0, 100.0], "Rare", "Shock", "Dahl").is_none());
    assert!(ThumbBadgeOverlay::build([10.0, 50.0, 100.0, 50.0], "Rare", "Shock", "Dahl").is_none());
}

#[test]
fn bounded_lru_cache_guard_enforces_entry_and_byte_limits_across_long_farming_session() {
    assert_eq!(clamp_thumb_cache_capacity(0), 1);
    assert_eq!(
        clamp_thumb_cache_capacity(MAX_THUMB_CACHE_CAPACITY + 999),
        MAX_THUMB_CACHE_CAPACITY
    );
    assert_eq!(sanitize_thumb_dims(0, 112), None);
    assert_eq!(sanitize_thumb_dims(256, 0), None);
    assert_eq!(
        sanitize_thumb_dims(100_000, 100_000),
        Some((MAX_THUMB_DIM_PX, MAX_THUMB_DIM_PX))
    );
    assert_eq!(estimate_thumb_rgba_bytes(0, 10), None);
    assert_eq!(estimate_thumb_rgba_bytes(256, 112), Some(256 * 112 * 4));

    assert!(safe_contain_fit_rect([f32::NAN, 0.0, 100.0, 100.0], (256, 112)).is_none());
    assert!(safe_contain_fit_rect([0.0, 0.0, 0.0, 100.0], (256, 112)).is_none());
    assert!(safe_contain_fit_rect([0.0, 0.0, 100.0, 100.0], (0, 112)).is_none());
    assert!(safe_contain_fit_rect([0.0, 0.0, 200.0, 100.0], (256, 112)).is_some());

    // Simulate a 5,000-item loot farming session against a strict 4-entry / 256x112*3-byte guard.
    let single_bytes = 256usize * 112 * 4;
    let mut guard: BoundedThumbCacheGuard<u64> =
        BoundedThumbCacheGuard::new(64, single_bytes * 3);
    assert!(guard.max_bytes() <= MAX_THUMB_BUDGET_BYTES);
    assert!(guard.insert_bytes(999_999, 0, 112).is_none());
    // Single oversized texture (1024x1024 = 4 MiB) exceeds byte cap and is rejected.
    assert!(guard.insert_bytes(888_888, 1024, 1024).is_none());

    for item_id in 0u64..5_000 {
        let adm = guard.insert_bytes(item_id, 256, 112);
        assert!(adm.is_some());
        assert!(guard.is_within_budget());
        assert!(guard.len() <= 3);
        assert!(guard.resident_bytes() <= single_bytes * 3);
    }
    assert!(guard.evictions() >= 4_997);

    // Touch oldest item and verify next insert evicts the second-oldest instead.
    let oldest = guard.lru_keys_oldest_first()[0];
    assert!(guard.touch(&oldest));
    let adm = guard.insert_bytes(9_001, 256, 112);
    assert!(adm.is_some());
    let adm = adm.unwrap_or_else(|| unreachable!());
    assert!(!adm.evicted_keys.contains(&oldest));
    assert!(guard.is_within_budget());
}
