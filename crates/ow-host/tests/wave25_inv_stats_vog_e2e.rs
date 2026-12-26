//! Wave 25B #1 E2E integration tests covering:
//! 1. Backpack quick-filter categories (`BackpackFilterCategory`), saturating trash & backpack
//!    sell-value totals, and non-bypassable level-requirement lock badges (`equip_level_lock_badge`,
//!    `InventoryState::confirm_action_for_level`, and `inventory_movie` helpers).
//! 2. `PlayerCombatStatsBreakdown` aggregation (base equipment + Maya skills + Class Mod + Relic +
//!    Badass 14-stat bonuses) with strict zero-division / NaN / Inf / negative sanitization.
//! 3. `AngelTransmissionPacingGuard` stem deduplication (bounded history ring), smooth
//!    fade-in/hold/fade-out opacity envelope (`0.0..=1.0`), and audio-only fallback when Bink
//!    media is unavailable.
//! 4. Compile-time `Send + Sync` bounds across all new public types.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_host::angel_vog::{
    AngelMediaMode, AngelPacingConfig, AngelTransmissionPacingGuard, AngelTransmissionPhase,
    DEFAULT_VOG_DEDUP_HISTORY_CAP, TransmissionTriggerResult,
};
use ow_host::inventory::{
    BackpackFilterCategory, BackpackItem, EquipLevelLockBadge, GearItem, GearSlotKind,
    InventoryActionOutcome, InventoryItemCardView, InventoryPanelFocus, InventoryState, ItemMark,
    can_equip_at_level, equip_level_lock_badge, filter_backpack_cards, filter_backpack_indices,
    total_backpack_value, total_backpack_value_from_cards, total_trash_sell_value,
    total_trash_sell_value_from_cards,
};
use ow_host::inventory_movie::{
    BackpackValueSummary, card_level_lock_badge, format_backpack_quick_filter_tag,
    format_backpack_value_footer, format_credits_u64_with_commas, format_level_lock_card_tag,
    summarize_backpack_values,
};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::sim::WorldAudioCue;
use ow_host::stats::{
    Badass14StatBonuses, BadassRankBonuses, BadassStatKind, BaseEquipmentStats,
    CombatModifierSource, MIN_RELOAD_DURATION_SEC, PlayerCombatStatsBreakdown,
};
use ow_host::weapon::WeaponStats;

fn assert_send_sync<T: Send + Sync>() {}

fn synth_weapon(name: &str, level: u32, value: i32, family: WeaponFamily) -> LoadoutSlot {
    let mut slot = LoadoutSlot::new(
        name,
        "Dahl",
        family,
        "Uncommon",
        level,
        WeaponStats::new(25.0, 0.25, None, None),
        GestaltParts::default(),
    );
    slot.monetary_value = value;
    slot.card_accuracy = Some(82.0);
    slot
}

fn synth_gear(id: u64, slot: GearSlotKind, title: &str, level: u32, value: i32) -> GearItem {
    GearItem::new(
        id,
        slot,
        title,
        "Anshin",
        "Rare",
        level,
        value,
        Vec::new(),
        None,
    )
}

#[test]
fn send_sync_bounds_for_all_wave25_types() {
    assert_send_sync::<BackpackFilterCategory>();
    assert_send_sync::<EquipLevelLockBadge>();
    assert_send_sync::<BackpackValueSummary>();
    assert_send_sync::<CombatModifierSource>();
    assert_send_sync::<BaseEquipmentStats>();
    assert_send_sync::<Badass14StatBonuses>();
    assert_send_sync::<PlayerCombatStatsBreakdown>();
    assert_send_sync::<AngelTransmissionPhase>();
    assert_send_sync::<AngelMediaMode>();
    assert_send_sync::<TransmissionTriggerResult>();
    assert_send_sync::<AngelPacingConfig>();
    assert_send_sync::<AngelTransmissionPacingGuard>();
}

#[test]
fn backpack_quick_filter_categories_cycle_and_partition_items() {
    assert_eq!(BackpackFilterCategory::ALL.len(), 6);
    let mut cur = BackpackFilterCategory::All;
    for expected in BackpackFilterCategory::ALL {
        assert_eq!(cur, expected);
        assert_eq!(BackpackFilterCategory::from_index(cur.index()), cur);
        cur = cur.next();
    }
    assert_eq!(cur, BackpackFilterCategory::All);
    assert_eq!(cur.prev(), BackpackFilterCategory::Relics);

    let mut w_mark = BackpackItem::Weapon {
        id: 10,
        slot: Box::new(synth_weapon("Test Repeater", 8, 250, WeaponFamily::Pistol)),
        mark: ItemMark::Junk,
    };
    let mut shield = synth_gear(11, GearSlotKind::Shield, "Test Shield", 8, 400);
    shield.mark = ItemMark::Favorite;
    let mut grenade = synth_gear(12, GearSlotKind::GrenadeMod, "Test Grenade", 12, 300);
    grenade.mark = ItemMark::Junk;
    let class_mod = synth_gear(13, GearSlotKind::ClassMod, "Test Mod", 8, 500);
    let relic = synth_gear(14, GearSlotKind::Relic, "Test Relic", 8, 600);

    // Ensure mutation keeps Junk mark on weapon.
    w_mark.set_mark(ItemMark::Junk);

    let items = vec![
        w_mark,
        BackpackItem::Gear(shield),
        BackpackItem::Gear(grenade),
        BackpackItem::Gear(class_mod),
        BackpackItem::Gear(relic),
    ];

    assert_eq!(
        filter_backpack_indices(&items, BackpackFilterCategory::All),
        vec![0, 1, 2, 3, 4]
    );
    assert_eq!(
        filter_backpack_indices(&items, BackpackFilterCategory::Weapons),
        vec![0]
    );
    assert_eq!(
        filter_backpack_indices(&items, BackpackFilterCategory::Shields),
        vec![1]
    );
    assert_eq!(
        filter_backpack_indices(&items, BackpackFilterCategory::Grenades),
        vec![2]
    );
    assert_eq!(
        filter_backpack_indices(&items, BackpackFilterCategory::ClassMods),
        vec![3]
    );
    assert_eq!(
        filter_backpack_indices(&items, BackpackFilterCategory::Relics),
        vec![4]
    );

    assert_eq!(total_trash_sell_value(&items), 550);
    assert_eq!(total_backpack_value(&items), 2050);

    // Verify quick-filter tag formatting in inventory_movie.
    assert_eq!(
        format_backpack_quick_filter_tag(BackpackFilterCategory::ClassMods),
        "FILTER [CLASS MODS]"
    );
}

#[test]
fn sell_value_totals_saturate_and_ignore_equipped_or_negative_values() {
    let mut state = InventoryState::new();
    state.open = true;
    let mut huge_a = synth_gear(201, GearSlotKind::Shield, "Huge A", 10, i32::MAX);
    huge_a.mark = ItemMark::Junk;
    let mut huge_b = synth_gear(202, GearSlotKind::Relic, "Huge B", 10, i32::MAX);
    huge_b.mark = ItemMark::Junk;
    let mut neg = synth_gear(203, GearSlotKind::ClassMod, "Broken Neg", 10, 1);
    neg.monetary_value = -500;
    neg.mark = ItemMark::Junk;

    state.backpack.push(BackpackItem::Gear(huge_a));
    state.backpack.push(BackpackItem::Gear(huge_b));
    state.backpack.push(BackpackItem::Gear(neg));

    let expected = (i32::MAX as u64) * 2;
    assert_eq!(state.total_trash_sell_value(), expected);
    assert_eq!(state.total_backpack_value(), expected);
    assert_eq!(
        state.filtered_backpack_indices(BackpackFilterCategory::Shields),
        vec![0]
    );

    // Plain-data card helpers ignore equipped trash and format large u64 values cleanly.
    let view = state
        .build_overlay_view(None, 0, 0, 10, &[0; 6], &[0; 6])
        .unwrap();
    let mut cards: Vec<InventoryItemCardView> = view.backpack_rows.clone();
    let mut eq_trash = cards
        .iter()
        .find(|c| c.gear_slot == Some(GearSlotKind::Shield))
        .unwrap()
        .clone();
    eq_trash.equipped = true;
    eq_trash.mark = ItemMark::Junk;
    eq_trash.monetary_value = 9999;
    cards.push(eq_trash);

    let relic_indices = filter_backpack_cards(&cards, BackpackFilterCategory::Relics);
    assert_eq!(relic_indices.len(), 1);
    assert_eq!(cards[relic_indices[0]].id, 202);
    assert_eq!(total_trash_sell_value_from_cards(&cards), expected);
    assert_eq!(total_backpack_value_from_cards(&cards), expected + 9999);
    assert_eq!(format_credits_u64_with_commas(expected), "$4,294,967,294");

    let summary = summarize_backpack_values(&cards);
    assert_eq!(summary.total_count, 4);
    assert_eq!(summary.trash_count, 3);
    let footer = format_backpack_value_footer(&cards);
    assert!(footer.contains("$4,294,967,294"));
    assert!(footer.contains("Trash (3)"));
}

#[test]
fn level_lock_badge_flags_over_leveled_drops_and_blocks_equip_bypass() {
    let ok = equip_level_lock_badge(8, 8);
    assert!(!ok.locked);
    assert_eq!(ok.levels_missing, 0);
    assert_eq!(ok.label, None);
    assert!(can_equip_at_level(8, 10));
    assert_eq!(format_level_lock_card_tag(8, 8), None);

    let locked = equip_level_lock_badge(15, 8);
    assert!(locked.locked);
    assert_eq!(locked.levels_missing, 7);
    assert_eq!(locked.label.as_deref(), Some("requires Lv 15"));
    assert!(!can_equip_at_level(15, 8));
    assert_eq!(
        format_level_lock_card_tag(15, 8).as_deref(),
        Some("LOCKED · requires Lv 15")
    );

    // Even above normal max level 80, lock MUST NOT silently clamp and bypass.
    let extreme = equip_level_lock_badge(95, 80);
    assert!(extreme.locked);
    assert_eq!(extreme.levels_missing, 15);
    assert_eq!(extreme.label.as_deref(), Some("requires Lv 95"));

    // Verify InventoryState::confirm_action_for_level blocks equipping an over-leveled weapon.
    let mut inv = InventoryState::new();
    inv.open = true;
    inv.focus = InventoryPanelFocus::Backpack;
    let starter = synth_weapon("Starter Pistol", 5, 100, WeaponFamily::Pistol);
    let over_leveled = synth_weapon("Future Sniper", 20, 900, WeaponFamily::SniperRifle);
    let mut loadout = Some(PlayLoadout::new(vec![starter]));
    let bp_id = inv.add_weapon_to_backpack(over_leveled).unwrap();

    let badge = inv.equip_level_lock_for_backpack_item(bp_id, 8).unwrap();
    assert!(badge.locked);
    assert_eq!(badge.label.as_deref(), Some("requires Lv 20"));

    let denied: InventoryActionOutcome = inv.confirm_action_for_level(&mut loadout, 8);
    assert!(denied.is_error);
    assert!(!denied.loadout_changed);
    assert_eq!(denied.audio_cue, Some(WorldAudioCue::VendorDenied));
    assert_eq!(denied.toast.as_deref(), Some("requires Lv 20"));
    assert_eq!(loadout.as_ref().unwrap().len(), 1);
    assert_eq!(inv.backpack.len(), 1);

    // Card helper matches identical lock verdict.
    let view = inv
        .build_overlay_view(loadout.as_ref(), 0, 0, 8, &[0; 6], &[0; 6])
        .unwrap();
    let card_badge = card_level_lock_badge(&view.backpack_rows[0], 8);
    assert_eq!(card_badge, badge);

    // Once player reaches Lv 20, equip succeeds cleanly.
    let allowed = inv.confirm_action_for_level(&mut loadout, 20);
    assert!(!allowed.is_error);
    assert!(allowed.loadout_changed);
    assert_eq!(loadout.as_ref().unwrap().len(), 2);
    assert_eq!(inv.backpack.len(), 0);
}

#[test]
fn player_combat_stats_breakdown_aggregates_all_sources_and_14_bar_stats() {
    let base = BaseEquipmentStats {
        max_health: 100.0,
        gun_damage: 50.0,
        fire_rate_rps: 4.0,
        reload_duration_sec: 2.0,
        crit_multiplier: 2.0,
        shield_capacity: 200.0,
        shield_recharge_rate: 40.0,
        shield_recharge_delay_sec: 3.0,
        elemental_effect_chance: 0.20,
        elemental_effect_damage_dps: 30.0,
        grenade_damage: 100.0,
        melee_damage: 40.0,
    };
    let skills = CombatModifierSource {
        max_health_pct: 10.0,
        gun_damage_pct: 20.0,
        fire_rate_pct: 15.0,
        reload_speed_pct: 25.0,
        elemental_effect_chance_pct: 10.0,
        ..CombatModifierSource::default()
    };
    let class_mod = CombatModifierSource {
        shield_capacity_pct: 25.0,
        shield_recharge_rate_pct: 10.0,
        elemental_effect_damage_pct: 30.0,
        crit_damage_pct: 20.0,
        recoil_reduction_pct: 15.0,
        ..CombatModifierSource::default()
    };
    let relic = CombatModifierSource {
        fire_rate_pct: 10.0,
        shield_recharge_delay_pct: 20.0,
        reload_speed_pct: 25.0,
        ..CombatModifierSource::default()
    };
    let mut bar = BadassRankBonuses::default();
    bar.add_pct(BadassStatKind::GunDamage, 10.0);
    bar.add_pct(BadassStatKind::FireRate, 25.0);
    bar.add_pct(BadassStatKind::ShieldCapacity, 15.0);
    bar.add_pct(BadassStatKind::CriticalHitDamage, 30.0);
    let bar14 = Badass14StatBonuses::from_bar_and_recoil(&bar, 10.0);
    assert_eq!(Badass14StatBonuses::STAT_COUNT, 14);
    assert_eq!(bar14.effective_entries().len(), 14);

    let bd = PlayerCombatStatsBreakdown::compute(&base, &skills, &class_mod, &relic, &bar14);
    assert!(bd.is_all_finite());
    assert_eq!(bd.lines().len(), 14);

    // Fire rate: 4.0 * (1 + (15 + 10 + 25)/100) = 6.0 rps
    assert!((bd.effective_fire_rate_rps - 6.0).abs() < 1e-4);
    // Reload duration: 2.0 / (1 + (25 + 25)/100) = 2.0 / 1.5
    assert!((bd.effective_reload_duration_sec - (2.0 / 1.5)).abs() < 1e-4);
    // Crit multiplier: 2.0 * (1 + (20 + 30)/100) = 3.0
    assert!((bd.effective_crit_multiplier - 3.0).abs() < 1e-4);
    // Shield capacity: 200 * (1 + (25 + 15)/100) = 280
    assert!((bd.effective_shield_capacity - 280.0).abs() < 1e-3);
    // Shield recharge rate: 40 * 1.10 = 44
    assert!((bd.effective_shield_recharge_rate - 44.0).abs() < 1e-3);
    // Shield recharge delay: 3.0 / 1.20 = 2.5
    assert!((bd.effective_shield_recharge_delay_sec - 2.5).abs() < 1e-4);
    // Elemental chance: 0.20 * 1.10 = 0.22
    assert!((bd.effective_elemental_effect_chance - 0.22).abs() < 1e-4);
    // Elemental DPS: 30.0 * 1.30 = 39.0
    assert!((bd.effective_elemental_effect_damage_dps - 39.0).abs() < 1e-3);
    // Recoil mult: 1.0 / (1 + (15 + 10)/100) = 0.8
    assert!((bd.effective_recoil_mult - 0.8).abs() < 1e-4);
    // Gun damage: 50 * 1.30 = 65 -> DPS = 65 * 6 = 390
    assert!((bd.effective_gun_damage - 65.0).abs() < 1e-3);
    assert!((bd.effective_dps_estimate - 390.0).abs() < 1e-2);

    // Turning BAR off zeroes only Badass contributions while preserving skill/COM/relic bonuses.
    let mut bar_off = bar14;
    bar_off.enabled = false;
    let bd_off = PlayerCombatStatsBreakdown::compute(&base, &skills, &class_mod, &relic, &bar_off);
    assert!(bd_off.effective_fire_rate_rps < bd.effective_fire_rate_rps);
    assert!(bd_off.effective_shield_capacity < bd.effective_shield_capacity);
    assert!(bd_off.effective_crit_multiplier < bd.effective_crit_multiplier);

    let summary = bd.format_summary_lines();
    assert_eq!(summary.len(), 3);
    for line in &summary {
        assert!(!line.contains("NaN") && !line.contains("inf"));
    }
}

#[test]
fn player_combat_stats_breakdown_guards_nan_inf_negative_and_zero_div() {
    let hostile_base = BaseEquipmentStats {
        max_health: 0.0,
        gun_damage: f32::NAN,
        fire_rate_rps: f32::INFINITY,
        reload_duration_sec: 0.0,
        crit_multiplier: -5.0,
        shield_capacity: f32::NEG_INFINITY,
        shield_recharge_rate: f32::NAN,
        shield_recharge_delay_sec: -10.0,
        elemental_effect_chance: 99.0,
        elemental_effect_damage_dps: f32::INFINITY,
        grenade_damage: f32::NAN,
        melee_damage: -1.0,
    };
    let hostile_mod = CombatModifierSource {
        max_health_pct: f32::NAN,
        shield_capacity_pct: f32::INFINITY,
        shield_recharge_rate_pct: -200.0,
        shield_recharge_delay_pct: -100.0,
        gun_damage_pct: f32::NEG_INFINITY,
        gun_accuracy_pct: -100.0,
        recoil_reduction_pct: -100.0,
        fire_rate_pct: f32::NAN,
        reload_speed_pct: -100.0,
        elemental_effect_chance_pct: 5000.0,
        elemental_effect_damage_pct: f32::INFINITY,
        crit_damage_pct: -50.0,
        grenade_damage_pct: f32::NAN,
        melee_damage_pct: f32::INFINITY,
    };
    let hostile_bar = Badass14StatBonuses {
        enabled: true,
        reload_speed_pct: -100.0,
        shield_recharge_delay_pct: -100.0,
        recoil_reduction_pct: f32::NAN,
        gun_accuracy_pct: f32::NEG_INFINITY,
        ..Badass14StatBonuses::default()
    };

    let bd = PlayerCombatStatsBreakdown::compute(
        &hostile_base,
        &hostile_mod,
        &hostile_mod,
        &hostile_mod,
        &hostile_bar,
    );
    assert!(bd.is_all_finite());
    assert!(bd.effective_reload_duration_sec >= MIN_RELOAD_DURATION_SEC);
    assert!(bd.effective_shield_recharge_delay_sec >= 0.0);
    assert!(bd.effective_elemental_effect_chance <= 1.0);
    assert_eq!(bd.effective_gun_damage, 0.0);
    assert_eq!(bd.effective_fire_rate_rps, 0.0);
    assert_eq!(bd.effective_shield_capacity, 0.0);
}

#[test]
fn angel_transmission_pacing_guard_dedups_fades_and_falls_back_to_audio_only() {
    let cfg = AngelPacingConfig {
        history_cap: 3,
        dedup_cooldown_sec: 2.5,
        fade_in_sec: 0.4,
        hold_sec: 1.0,
        fade_out_sec: 0.5,
    };
    let mut guard = AngelTransmissionPacingGuard::new(cfg);
    assert_eq!(guard.phase(), AngelTransmissionPhase::Idle);
    assert_eq!(guard.opacity(), 0.0);
    assert_eq!(guard.history_cap(), 3);
    assert!(!guard.should_play_audio());
    assert!(!guard.should_render_portrait());

    // Default config exposes bounded history cap.
    assert_eq!(
        AngelTransmissionPacingGuard::with_defaults().history_cap(),
        DEFAULT_VOG_DEDUP_HISTORY_CAP
    );

    // Invalid / path-traversal stems are rejected cleanly.
    assert_eq!(
        guard.trigger("../bad_stem", true),
        TransmissionTriggerResult::RejectedInvalidStem
    );
    assert_eq!(
        guard.trigger("   ", true),
        TransmissionTriggerResult::RejectedInvalidStem
    );

    // Accept synthetic stem with Bink available -> smooth fade-in -> hold -> fade-out -> idle.
    assert_eq!(
        guard.trigger("Ak_Play_VO_Synth_01_echo_Angel.bik", true),
        TransmissionTriggerResult::Accepted {
            media_mode: AngelMediaMode::BinkVideo
        }
    );
    assert_eq!(guard.phase(), AngelTransmissionPhase::FadeIn);
    assert_eq!(guard.active_stem(), Some("VO_Synth_01_echo_Angel"));
    assert!(!guard.is_audio_only_fallback());
    assert!(guard.should_play_audio());

    // Rapid duplicate with differing case/prefix/extension is suppressed.
    assert_eq!(
        guard.trigger("vo_synth_01_echo_angel", true),
        TransmissionTriggerResult::Deduplicated {
            stem: "vo_synth_01_echo_angel".to_string()
        }
    );
    assert_eq!(guard.dedup_suppressed_count(), 1);

    // Non-finite / negative dt ticks are ignored.
    assert_eq!(guard.tick(f32::NAN), 0.0);
    assert_eq!(guard.tick(f32::INFINITY), 0.0);
    assert_eq!(guard.tick(-1.0), 0.0);

    // Mid-fade-in opacity is strictly inside (0, 1).
    let op_mid = guard.tick(0.2);
    assert!(op_mid > 0.0 && op_mid < 1.0);
    assert!(guard.should_render_portrait());
    assert!((guard.portrait_opacity() - op_mid).abs() < 1e-6);

    // Advance into Hold (opacity = 1.0).
    let op_hold = guard.tick(0.25);
    assert_eq!(guard.phase(), AngelTransmissionPhase::Hold);
    assert!((op_hold - 1.0).abs() < 1e-6);

    // Advance into FadeOut (smoothly decaying in (0, 1)).
    let op_out = guard.tick(1.2);
    assert_eq!(guard.phase(), AngelTransmissionPhase::FadeOut);
    assert!(op_out > 0.0 && op_out < 1.0);

    // Finish fade-out to Idle.
    let op_end = guard.tick(0.5);
    assert_eq!(guard.phase(), AngelTransmissionPhase::Idle);
    assert_eq!(op_end, 0.0);
    assert!(!guard.should_play_audio());
    assert!(!guard.should_render_portrait());

    // Cooldown still suppresses immediate replay of the same stem right after fade-out (total elapsed 2.15s <= 2.5s).
    assert!(matches!(
        guard.trigger("VO_Synth_01_echo_Angel", true),
        TransmissionTriggerResult::Deduplicated { .. }
    ));

    // Once cooldown expires (2.15s + 0.5s = 2.65s > 2.5s), audio-only fallback triggers cleanly when Bink media is unavailable.
    let _ = guard.tick(0.5);
    assert_eq!(
        guard.trigger("VO_Synth_02_echo_Angel", false),
        TransmissionTriggerResult::Accepted {
            media_mode: AngelMediaMode::AudioOnlyFallback
        }
    );
    assert!(guard.is_audio_only_fallback());
    assert!(guard.should_play_audio());
    let env_op = guard.tick(0.4);
    assert!((env_op - 1.0).abs() < 1e-6);
    assert_eq!(guard.portrait_opacity(), 0.0);
    assert!(!guard.should_render_portrait());

    // Early request_fade_out decays smoothly from current opacity.
    guard.request_fade_out();
    assert_eq!(guard.phase(), AngelTransmissionPhase::FadeOut);
    let mid_early = guard.tick(0.25);
    assert!(mid_early > 0.0 && mid_early < 1.0);

    // Bounded history ring never exceeds `history_cap = 3`.
    assert_eq!(
        guard.trigger("VO_Synth_03_echo_Angel", false),
        TransmissionTriggerResult::Accepted {
            media_mode: AngelMediaMode::AudioOnlyFallback
        }
    );
    assert_eq!(
        guard.trigger("VO_Synth_04_echo_Angel", false),
        TransmissionTriggerResult::Accepted {
            media_mode: AngelMediaMode::AudioOnlyFallback
        }
    );
    assert_eq!(
        guard.trigger("VO_Synth_05_echo_Angel", false),
        TransmissionTriggerResult::Accepted {
            media_mode: AngelMediaMode::AudioOnlyFallback
        }
    );
    assert_eq!(guard.history_len(), 3);
    assert_eq!(guard.accepted_count(), 5);

    guard.reset();
    assert_eq!(guard.history_len(), 0);
    assert_eq!(guard.phase(), AngelTransmissionPhase::Idle);
    assert_eq!(guard.dedup_suppressed_count(), 0);
}
