//! Wave 18B #4 E2E tests: Pause Menu graphics toggles (`ssao`, `bloom`, `ink_outlines`,
//! `shadow_quality`) and interactive conflict-swapping `KeybindMap` remapping with
//! backwards-compatible persistence.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_host::pause_movie::{
    HostUserOptions, KeybindAction, KeybindCode, KeybindMap, KeybindRebindOutcome,
    OptionsCategory, OptionsMenuAction, OptionsMenuState, OptionsRow, PauseMenuKey,
    PauseMovieAction, PauseMovieState, ShadowQualityPreset,
};

fn assert_send_sync_copy<T: Send + Sync + Copy>() {}

#[test]
fn types_are_send_sync_copy() {
    assert_send_sync_copy::<ShadowQualityPreset>();
    assert_send_sync_copy::<KeybindAction>();
    assert_send_sync_copy::<KeybindCode>();
    assert_send_sync_copy::<KeybindRebindOutcome>();
    assert_send_sync_copy::<KeybindMap>();
    assert_send_sync_copy::<HostUserOptions>();
}

#[test]
fn graphics_toggle_defaults_and_video_tab_cycling() {
    let opts = HostUserOptions::default();
    assert!(opts.ssao_enabled);
    assert!(opts.bloom_enabled);
    assert!(opts.ink_outlines_enabled);
    assert_eq!(opts.shadow_quality, ShadowQualityPreset::High);

    // Preset cycling wraparound both directions.
    assert_eq!(
        ShadowQualityPreset::High.cycle(1),
        ShadowQualityPreset::Off
    );
    assert_eq!(
        ShadowQualityPreset::Off.cycle(-1),
        ShadowQualityPreset::High
    );
    assert_eq!(
        ShadowQualityPreset::Off.cycle(1),
        ShadowQualityPreset::Low
    );
    assert_eq!(
        ShadowQualityPreset::Low.cycle(1),
        ShadowQualityPreset::Medium
    );
    assert_eq!(
        ShadowQualityPreset::Medium.cycle(1),
        ShadowQualityPreset::High
    );

    // Interactive PauseMovieState Video tab navigation & toggling.
    let mut pm = PauseMovieState::bl2_default();
    pm.open_options();
    pm.set_options_category(OptionsCategory::Video);
    assert_eq!(pm.options_menu.row_count(), 10);

    // SSAO toggle.
    assert!(pm.select_options_row(OptionsRow::SsaoEnabled));
    assert_eq!(
        pm.options_menu.format_row_label(OptionsRow::SsaoEnabled),
        "SSAO: ON"
    );
    assert!(matches!(
        pm.handle_key_input(PauseMenuKey::Enter),
        Some(PauseMovieAction::OptionsChanged(o)) if !o.ssao_enabled
    ));
    assert_eq!(
        pm.options_menu.format_row_label(OptionsRow::SsaoEnabled),
        "SSAO: OFF"
    );

    // Bloom toggle.
    assert!(pm.select_options_row(OptionsRow::BloomEnabled));
    assert_eq!(
        pm.options_menu.format_row_label(OptionsRow::BloomEnabled),
        "BLOOM: ON"
    );
    assert!(matches!(
        pm.handle_key_input(PauseMenuKey::Space),
        Some(PauseMovieAction::OptionsChanged(o)) if !o.bloom_enabled
    ));
    assert_eq!(
        pm.options_menu.format_row_label(OptionsRow::BloomEnabled),
        "BLOOM: OFF"
    );

    // Ink outlines toggle.
    assert!(pm.select_options_row(OptionsRow::InkOutlinesEnabled));
    assert_eq!(
        pm.options_menu
            .format_row_label(OptionsRow::InkOutlinesEnabled),
        "INK OUTLINES: ON"
    );
    assert!(matches!(
        pm.handle_key_input(PauseMenuKey::Enter),
        Some(PauseMovieAction::OptionsChanged(o)) if !o.ink_outlines_enabled
    ));
    assert_eq!(
        pm.options_menu
            .format_row_label(OptionsRow::InkOutlinesEnabled),
        "INK OUTLINES: OFF"
    );

    // Shadow quality preset cycling via Left/Right and mouse click left/right thirds.
    assert!(pm.select_options_row(OptionsRow::ShadowQuality));
    assert_eq!(
        pm.options_menu.format_row_label(OptionsRow::ShadowQuality),
        "SHADOW QUALITY: < HIGH >"
    );
    assert!(matches!(
        pm.handle_key_input(PauseMenuKey::Left),
        Some(PauseMovieAction::OptionsChanged(o)) if o.shadow_quality == ShadowQualityPreset::Medium
    ));
    assert_eq!(
        pm.options_menu.format_row_label(OptionsRow::ShadowQuality),
        "SHADOW QUALITY: < MEDIUM >"
    );
    assert!(matches!(
        pm.handle_key_input(PauseMenuKey::Right),
        Some(PauseMovieAction::OptionsChanged(o)) if o.shadow_quality == ShadowQualityPreset::High
    ));
    assert!(matches!(
        pm.handle_key_input(PauseMenuKey::Right),
        Some(PauseMovieAction::OptionsChanged(o)) if o.shadow_quality == ShadowQualityPreset::Off
    ));
    assert_eq!(
        pm.options_menu.format_row_label(OptionsRow::ShadowQuality),
        "SHADOW QUALITY: < OFF >"
    );

    let shadow_idx = pm
        .options_menu
        .rows()
        .iter()
        .position(|r| *r == OptionsRow::ShadowQuality)
        .expect("ShadowQuality row must exist in Video tab");
    assert!(matches!(
        pm.options_menu.click_row(shadow_idx, 0.8),
        Some(OptionsMenuAction::OptionsChanged(o)) if o.shadow_quality == ShadowQualityPreset::Low
    ));
    assert!(matches!(
        pm.options_menu.click_row(shadow_idx, 0.1),
        Some(OptionsMenuAction::OptionsChanged(o)) if o.shadow_quality == ShadowQualityPreset::Off
    ));
}

#[test]
fn legacy_config_backwards_compatible_and_malformed_values_fallback() {
    // Older config text lacking all Wave 18B graphics & keybind keys parses cleanly with defaults.
    let legacy_cfg = "\
        # Legacy options file before Wave 18B\n\
        fov_deg=98.0\n\
        mouse_sensitivity=1.4\n\
        invert_y=true\n\
        vsync=false\n\
        fps_cap=120\n\
        master_volume=0.75\n\
        subtitles_enabled=false\n";
    let parsed = HostUserOptions::parse_ini_str(legacy_cfg);
    assert_eq!(parsed.fov_deg, 98.0);
    assert_eq!(parsed.mouse_sensitivity, 1.4);
    assert!(parsed.invert_y);
    assert!(!parsed.vsync);
    assert_eq!(parsed.master_volume, 0.75);
    assert!(!parsed.subtitles_enabled);
    assert!(parsed.ssao_enabled);
    assert!(parsed.bloom_enabled);
    assert!(parsed.ink_outlines_enabled);
    assert_eq!(parsed.shadow_quality, ShadowQualityPreset::High);
    assert_eq!(parsed.keybinds, KeybindMap::default());
    assert!(parsed.keybinds.all_unique());

    // Malformed / unknown values fall back cleanly to defaults with zero panics.
    let corrupt_cfg = "\
        ssao_enabled=definitely_not_a_bool\n\
        bloom_enabled=maybe\n\
        ink_outlines_enabled=42\n\
        shadow_quality=ultra_nightmare\n\
        keybind_jump=not_a_real_key\n\
        keybind_reload=\n\
        keybind_unknown_action=Z\n";
    let sanitized = HostUserOptions::parse_ini_str(corrupt_cfg);
    assert!(sanitized.ssao_enabled);
    assert!(sanitized.bloom_enabled);
    assert!(sanitized.ink_outlines_enabled);
    assert_eq!(sanitized.shadow_quality, ShadowQualityPreset::High);
    assert_eq!(sanitized.keybinds, KeybindMap::default());

    // Hand-edited alias keys work cleanly.
    let aliased_cfg = "\
        ssao=off\n\
        bloom=0\n\
        ink_outlines=false\n\
        shadows=med\n\
        keybind_jump=mouse4\n";
    let aliased = HostUserOptions::parse_ini_str(aliased_cfg);
    assert!(!aliased.ssao_enabled);
    assert!(!aliased.bloom_enabled);
    assert!(!aliased.ink_outlines_enabled);
    assert_eq!(aliased.shadow_quality, ShadowQualityPreset::Medium);
    assert_eq!(aliased.keybinds.get(KeybindAction::Jump), KeybindCode::Mouse4);
    assert!(aliased.keybinds.all_unique());
}

#[test]
fn keybind_map_conflict_swap_reset_and_uniqueness_invariant() {
    let mut map = KeybindMap::default();
    assert!(map.all_unique());

    // Every action has a distinct default key and round-trips through config tokens.
    for action in KeybindAction::ALL {
        let key = map.get(action);
        assert_eq!(key, action.default_key());
        assert_eq!(KeybindAction::from_config_key(action.config_key()), Some(action));
        assert_eq!(KeybindCode::parse_config_str(key.label()), Some(key));
        assert_eq!(map.find_action_for_key(key), Some(action));
    }

    // Rebinding to the same key is a no-op.
    assert_eq!(
        map.rebind(KeybindAction::Jump, KeybindCode::Space),
        KeybindRebindOutcome::Unchanged
    );

    // Rebinding to an unused key moves cleanly with no swap.
    assert_eq!(
        map.rebind(KeybindAction::WeaponInspect, KeybindCode::Y),
        KeybindRebindOutcome::Rebound {
            action: KeybindAction::WeaponInspect,
            previous_key: KeybindCode::T,
            new_key: KeybindCode::Y,
        }
    );
    assert_eq!(map.get(KeybindAction::WeaponInspect), KeybindCode::Y);
    assert_eq!(map.find_action_for_key(KeybindCode::T), None);
    assert!(map.all_unique());

    // Conflict-swap: rebinding Reload (R) to Melee's key (V) swaps Melee cleanly to R.
    assert_eq!(
        map.rebind(KeybindAction::Reload, KeybindCode::V),
        KeybindRebindOutcome::Swapped {
            action: KeybindAction::Reload,
            swapped_with: KeybindAction::Melee,
            previous_key: KeybindCode::R,
            new_key: KeybindCode::V,
        }
    );
    assert_eq!(map.get(KeybindAction::Reload), KeybindCode::V);
    assert_eq!(map.get(KeybindAction::Melee), KeybindCode::R);
    assert!(map.all_unique());

    // Hand-edited conflicting config text resolves via swap, leaving zero duplicate/unbound keys.
    let conflicting_cfg = "keybind_jump=F\n";
    let resolved = HostUserOptions::parse_ini_str(conflicting_cfg);
    assert_eq!(resolved.keybinds.get(KeybindAction::Jump), KeybindCode::F);
    assert_eq!(
        resolved.keybinds.get(KeybindAction::ActionSkill),
        KeybindCode::Space
    );
    assert!(resolved.keybinds.all_unique());

    // Reset to defaults restores every keybind cleanly.
    assert!(map.reset_defaults());
    assert_eq!(map, KeybindMap::default());
    assert!(!map.reset_defaults());
}

#[test]
fn graphics_and_keybinds_roundtrip_persistence_and_dirty_tracking() {
    let unique = format!(
        "ow_w18b_pause_opts_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    );
    let root_tmp = std::env::temp_dir().join(unique);
    let cfg_path = root_tmp.join("options.cfg");

    let mut menu = OptionsMenuState::new(HostUserOptions::default());
    menu.set_options_persist_path(Some(cfg_path.clone()));
    assert!(!menu.is_persist_dirty());

    // No-op rebind must not mark dirty or write to disk.
    assert_eq!(
        menu.rebind_key(KeybindAction::Reload, KeybindCode::R),
        KeybindRebindOutcome::Unchanged
    );
    assert!(!menu.is_persist_dirty());
    assert!(!menu.is_options_dirty());

    // Toggle graphics options and swap Reload/Melee keybinds.
    menu.set_category(OptionsCategory::Video);
    assert!(menu.select_row(OptionsRow::SsaoEnabled));
    let _ = menu.handle_nav_input(PauseNavOrKey::Enter.into());
    assert!(menu.select_row(OptionsRow::BloomEnabled));
    let _ = menu.handle_nav_input(PauseNavOrKey::Enter.into());
    assert!(menu.select_row(OptionsRow::InkOutlinesEnabled));
    let _ = menu.handle_nav_input(PauseNavOrKey::Enter.into());
    assert!(menu.select_row(OptionsRow::ShadowQuality));
    let _ = menu.handle_nav_input(PauseNavOrKey::Left.into());
    assert_eq!(
        menu.rebind_key(KeybindAction::Reload, KeybindCode::V),
        KeybindRebindOutcome::Swapped {
            action: KeybindAction::Reload,
            swapped_with: KeybindAction::Melee,
            previous_key: KeybindCode::R,
            new_key: KeybindCode::V,
        }
    );
    assert!(menu.is_persist_dirty());
    assert!(menu.is_options_dirty());

    // Flush atomically to disk and reload into a fresh HostUserOptions.
    assert_eq!(menu.flush_options_if_dirty().expect("flush options"), true);
    assert!(!menu.is_persist_dirty());
    assert_eq!(menu.flush_options_if_dirty().expect("second flush noop"), false);

    let reloaded = HostUserOptions::load_from_path(&cfg_path);
    assert!(!reloaded.ssao_enabled);
    assert!(!reloaded.bloom_enabled);
    assert!(!reloaded.ink_outlines_enabled);
    assert_eq!(reloaded.shadow_quality, ShadowQualityPreset::Medium);
    assert_eq!(reloaded.keybinds.get(KeybindAction::Reload), KeybindCode::V);
    assert_eq!(reloaded.keybinds.get(KeybindAction::Melee), KeybindCode::R);
    assert!(reloaded.keybinds.all_unique());
    assert_eq!(reloaded, menu.options);

    // Reset keybinds via OptionsMenuState marks dirty and persists cleanly.
    assert!(menu.reset_keybinds());
    assert!(menu.is_persist_dirty());
    assert_eq!(menu.flush_options_if_dirty().expect("flush reset"), true);
    let reloaded_reset = HostUserOptions::load_from_path(&cfg_path);
    assert_eq!(reloaded_reset.keybinds, KeybindMap::default());
    // Graphics toggles remain untouched by keybind-only reset.
    assert!(!reloaded_reset.ssao_enabled);
    assert!(!reloaded_reset.bloom_enabled);
    assert!(!reloaded_reset.ink_outlines_enabled);
    assert_eq!(reloaded_reset.shadow_quality, ShadowQualityPreset::Medium);

    // Full ResetDefaults restores both graphics toggles and keybinds.
    assert!(menu.options.reset_defaults());
    assert_eq!(menu.options, HostUserOptions::default());

    let _ = std::fs::remove_dir_all(&root_tmp);
}

// Local helper alias to keep test readable.
use ow_host::pause_movie::PauseNavInput;

enum PauseNavOrKey {
    Enter,
    Left,
}

impl From<PauseNavOrKey> for PauseNavInput {
    fn from(value: PauseNavOrKey) -> Self {
        match value {
            PauseNavOrKey::Enter => Self::Confirm,
            PauseNavOrKey::Left => Self::Left,
        }
    }
}
