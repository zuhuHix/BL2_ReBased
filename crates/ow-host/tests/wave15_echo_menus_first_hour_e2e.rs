//! Wave 15 #3 end-to-end verification tests for First-Hour ECHO Menus polish:
//! 1. Map fog-of-war bounded 64x64 grid, NaN/Inf/out-of-bounds guards, custom waypoint pin, and
//!    clamped zoom/pan bounds across all four First-Hour maps (`Glacial_P`, `SouthernShelf_P`,
//!    `Ice_P`, `Sanctuary_P`).
//! 2. Mission difficulty tiers (`Trivial`, `Normal`, `Tough`, `Hard`, `Impossible`), sort cycling
//!    (`Region`, `Difficulty`/Level, `Status`), and objective completion strikethrough / `[OPTIONAL]`
//!    badge formatting.
//! 3. Inventory side-by-side stat delta arrows (Weapon, Shield with inverted Recharge Delay,
//!    Grenade with `UNVERIFIED` lower-is-better Fuse Time), sort cycling + Equipped-first ordering,
//!    and Favorite/Trash badge mutual exclusivity.
//! 4. Fast Travel First-Hour region progression, locked-destination hint formatting, and the
//!    `Glacial_P` wake-up hide guard (`#1365`).
//!
//! All values are synthetic (`AGENTS.md` rule 9).

use ow_assets::mission_log::MissionDifficultyThresholds;
use ow_host::fast_travel_movie::{
    FIRST_HOUR_REGION_ORDER, FastTravelDestinationStatus, build_vertical_slice_stations,
    filter_travelable_stations, format_locked_destination_hint, group_first_hour_regions,
};
use ow_host::inventory::{
    CompareArrow, InventoryItemCardView, InventoryPanelFocus, InventoryState, InventoryStatRowView,
};
use ow_host::inventory_movie::{
    COMPARE_BETTER_HEX, COMPARE_EQUAL_HEX, COMPARE_WORSE_HEX, CompareStatKind, InventorySortMode,
    ItemMarkBadge, StatDeltaKind, build_side_by_side_compare_deltas, sort_backpack_card_indices,
    sort_backpack_with_equipped_first, validate_mark_badge_integrity,
};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::weapon::WeaponStats;
use ow_host::map_movie::{
    DEFAULT_FOG_CELL_WORLD_SIZE, DEFAULT_FOG_GRID_DIM, FIRST_HOUR_MAP_IDS, FogOfWarGrid,
    MAP_MAX_SCALE, MAP_MIN_SCALE, MAX_FOG_GRID_CELLS, clamp_pan_bounded, first_hour_map_bounds,
    is_first_hour_map, smooth_zoom_scale,
};
use ow_host::missions_movie::{
    MissionDifficultyTier, MissionObjectiveRecord, MissionSortMode, format_objective_badge_html,
    format_objective_badge_text, mission_difficulty_color_hex,
};
use std::collections::BTreeSet;

fn synth_weapon(
    name: &str,
    manufacturer: &str,
    family: WeaponFamily,
    rarity: &str,
    level: u32,
    dmg: f64,
    fire_interval: f64,
    reload_s: f64,
    clip: i32,
) -> LoadoutSlot {
    let mut ws = WeaponStats::new(dmg, fire_interval, Some(1.0), Some(4000.0));
    ws.reload_time = Some(reload_s);
    ws.clip_size = Some(clip);
    ws.initial_clip = Some(clip);
    ws.spread_degrees = 1.2;
    LoadoutSlot::new(name, manufacturer, family, rarity, level, ws, GestaltParts::default())
}

fn sample_template_card() -> InventoryItemCardView {
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("Synth Pistol A", "Jakobs", WeaponFamily::Pistol, "Common", 6, 30.0, 0.25, 2.2, 10),
        synth_weapon("Synth Pistol B", "Dahl", WeaponFamily::Smg, "Rare", 8, 42.0, 0.15, 1.8, 24),
    ]));
    let mut inv = InventoryState::new();
    let _ = inv.add_weapon(
        synth_weapon("Synth Backpack Rifle", "Torgue", WeaponFamily::Smg, "Uncommon", 7, 36.0, 0.20, 2.0, 18),
        &mut loadout,
    );
    let _ = inv.open(Some(0));
    inv.focus = InventoryPanelFocus::Backpack;
    let view = inv.build_overlay_view(
        loadout.as_ref(),
        1_200,
        6,
        8,
        &[100, 100, 100, 40, 30, 6],
        &[200, 200, 200, 80, 60, 10],
    );
    let view = view.expect("sample overlay view must be Some");
    view.selected_card
        .clone()
        .or_else(|| view.equipped_weapons.iter().find_map(|c| c.clone()))
        .expect("sample overlay view must contain at least one card")
}

fn clone_stat(
    template: &InventoryStatRowView,
    key: &str,
    label: &str,
    value: f32,
    higher_is_better: Option<bool>,
) -> InventoryStatRowView {
    let mut s = template.clone();
    s.key = key.to_string();
    s.label = label.to_string();
    s.display = String::new();
    s.value = value;
    s.pellets = None;
    s.decimals = 1;
    s.higher_is_better = higher_is_better;
    s.icon = String::new();
    s.compare = CompareArrow::None;
    s
}

#[test]
fn map_fog_of_war_bounds_fraction_and_first_hour_clamp() {
    let mut fog = FogOfWarGrid::new("Sanctuary_P", DEFAULT_FOG_CELL_WORLD_SIZE);
    assert_eq!(fog.max_cells(), DEFAULT_FOG_GRID_DIM * DEFAULT_FOG_GRID_DIM);
    assert_eq!(fog.max_cells(), MAX_FOG_GRID_CELLS);
    assert_eq!(fog.explored_fraction(), 0.0);

    // NaN / Inf / negative radius inputs must safely reveal 0 cells.
    assert_eq!(fog.reveal_around([f64::NAN, 0.0], 1024.0), 0);
    assert_eq!(fog.reveal_around([0.0, f64::INFINITY], 1024.0), 0);
    assert_eq!(fog.reveal_around([0.0, 0.0], f64::NAN), 0);
    assert_eq!(fog.reveal_around([0.0, 0.0], -512.0), 0);
    assert_eq!(fog.revealed_cell_count(), 0);

    // Valid reveal grows fraction monotonically without exceeding 1.0.
    let first = fog.reveal_around([0.0, 0.0], 1024.0);
    assert!(first > 0);
    let frac1 = fog.explored_fraction();
    assert!(frac1 > 0.0 && frac1 <= 1.0);

    let repeat = fog.reveal_around([0.0, 0.0], 1024.0);
    assert_eq!(repeat, 0);
    assert_eq!(fog.explored_fraction(), frac1);

    let second = fog.reveal_around([8192.0, 8192.0], 1024.0);
    assert!(second > 0);
    let frac2 = fog.explored_fraction();
    assert!(frac2 > frac1 && frac2 <= 1.0);

    // Bounded capacity cap must never exceed 64x64 = 4096 cells.
    for step in 0..80 {
        let x = (step as f64) * 32_768.0;
        let _ = fog.reveal_around([x, 0.0], 16_384.0);
    }
    assert!(fog.revealed_cell_count() <= MAX_FOG_GRID_CELLS);
    assert!(fog.explored_fraction() <= 1.0);

    // Map reset clears visited cells on transition.
    assert!(fog.reset_for_map("SouthernShelf_P"));
    assert_eq!(fog.revealed_cell_count(), 0);
    assert_eq!(fog.explored_fraction(), 0.0);

    // All four First-Hour maps expose valid bounded rects and clamped zoom/pan.
    assert_eq!(FIRST_HOUR_MAP_IDS.len(), 4);
    for map_id in FIRST_HOUR_MAP_IDS {
        assert!(is_first_hour_map(map_id));
        let rect = first_hour_map_bounds(map_id).expect("first-hour map must have bounds");
        let zoomed_hi = smooth_zoom_scale(MAP_MIN_SCALE, 9999.0, 1.0);
        let zoomed_lo = smooth_zoom_scale(MAP_MAX_SCALE, -9999.0, 1.0);
        assert!(zoomed_hi <= MAP_MAX_SCALE + 1.0e-6);
        assert!(zoomed_lo >= MAP_MIN_SCALE - 1.0e-6);

        let clamped = clamp_pan_bounded([1.0e6, -1.0e6], [0.0, 0.0], Some(rect), zoomed_hi);
        assert!(clamped[0].is_finite() && clamped[1].is_finite());
        assert!(clamped[0].abs() < 1.0e6 && clamped[1].abs() < 1.0e6);
    }
    assert!(!is_first_hour_map("UnknownZone_P"));
    assert!(first_hour_map_bounds("UnknownZone_P").is_none());
}

#[test]
fn missions_difficulty_tiers_sort_cycle_and_objective_badges() {
    let thresholds = MissionDifficultyThresholds::default();
    let tiers = [
        MissionDifficultyTier::for_levels(2, 10, &thresholds),
        MissionDifficultyTier::for_levels(10, 10, &thresholds),
        MissionDifficultyTier::for_levels(11, 10, &thresholds),
        MissionDifficultyTier::for_levels(13, 10, &thresholds),
        MissionDifficultyTier::for_levels(16, 10, &thresholds),
    ];
    assert_eq!(
        tiers,
        [
            MissionDifficultyTier::Trivial,
            MissionDifficultyTier::Normal,
            MissionDifficultyTier::Tough,
            MissionDifficultyTier::Hard,
            MissionDifficultyTier::Impossible,
        ]
    );

    // Every tier carries a distinct color token matching mission_difficulty_color_hex.
    let mut colors = BTreeSet::new();
    for tier in MissionDifficultyTier::ALL {
        assert_eq!(tier.color_hex(), mission_difficulty_color_hex(tier.frame_label()));
        assert!(colors.insert(tier.color_u32()));
    }
    assert_eq!(colors.len(), 5);

    // Sort mode cycles Region -> Difficulty (level sort) -> Status -> Region.
    let start = MissionSortMode::Region;
    assert!(!start.is_level_sort());
    let second = start.next();
    assert_eq!(second, MissionSortMode::Difficulty);
    assert!(second.is_level_sort());
    let third = second.next();
    assert_eq!(third, MissionSortMode::Status);
    assert!(!third.is_level_sort());
    assert_eq!(third.next(), MissionSortMode::Region);

    // Objective completion strikethrough and optional badge formatting.
    let done_opt = MissionObjectiveRecord {
        text: "Activate beacon <alpha>".to_string(),
        progress: 3,
        count: 3,
        done: true,
        optional: true,
    };
    let text = format_objective_badge_text(&done_opt);
    assert!(text.starts_with("[DONE]"));
    assert!(text.contains("[OPTIONAL]"));
    assert!(text.contains("3/3"));

    let html = format_objective_badge_html(&done_opt);
    assert!(html.starts_with("<s>") && html.ends_with("</s>"));
    assert!(html.contains("&lt;alpha&gt;"));
    assert!(html.contains("[OPTIONAL]"));
    assert!(html.contains("#A4E8F3"));

    let active_req = MissionObjectiveRecord {
        text: "Reach Sanctuary".to_string(),
        progress: 0,
        count: 1,
        done: false,
        optional: false,
    };
    assert_eq!(format_objective_badge_text(&active_req), "[ ] Reach Sanctuary");
    assert_eq!(format_objective_badge_html(&active_req), "Reach Sanctuary");
}

#[test]
fn inventory_stat_deltas_shield_delay_inversion_sort_and_marks() {
    let tpl_card = sample_template_card();
    let tpl_stat = tpl_card.stats.first().cloned().expect("template card must have a stat row");

    // Weapon stat delta comparison: Damage, Accuracy, FireRate, ReloadTime (lower=Better), MagSize.
    let mut candidate_weapon = tpl_card.clone();
    candidate_weapon.id = 10;
    candidate_weapon.title = "Synth SMG B".to_string();
    candidate_weapon.manufacturer = "Dahl".to_string();
    candidate_weapon.rarity_name = "Rare".to_string();
    candidate_weapon.monetary_value = 450;
    candidate_weapon.stats = vec![
        clone_stat(&tpl_stat, "damage", "Damage", 40.0, Some(true)),
        clone_stat(&tpl_stat, "accuracy", "Accuracy", 88.0, Some(true)),
        clone_stat(&tpl_stat, "fire_rate", "Fire Rate", 8.0, Some(true)),
        clone_stat(&tpl_stat, "reload_time", "Reload Speed", 1.7, Some(false)),
        clone_stat(&tpl_stat, "magazine_size", "Magazine Size", 28.0, Some(true)),
    ];

    let mut equipped_weapon = tpl_card.clone();
    equipped_weapon.id = 11;
    equipped_weapon.title = "Synth SMG A".to_string();
    equipped_weapon.manufacturer = "Jakobs".to_string();
    equipped_weapon.rarity_name = "Uncommon".to_string();
    equipped_weapon.monetary_value = 300;
    equipped_weapon.stats = vec![
        clone_stat(&tpl_stat, "damage", "Damage", 32.0, Some(true)),
        clone_stat(&tpl_stat, "accuracy", "Accuracy", 92.0, Some(true)),
        clone_stat(&tpl_stat, "fire_rate", "Fire Rate", 8.0, Some(true)),
        clone_stat(&tpl_stat, "reload_time", "Reload Speed", 2.4, Some(false)),
        clone_stat(&tpl_stat, "magazine_size", "Magazine Size", 36.0, Some(true)),
    ];
    let w_deltas = build_side_by_side_compare_deltas(&candidate_weapon, &equipped_weapon);
    assert_eq!(w_deltas.len(), 5);
    assert_eq!(w_deltas[0].delta_kind(), StatDeltaKind::Better);
    assert_eq!(w_deltas[0].color_hex, COMPARE_BETTER_HEX);
    assert_eq!(w_deltas[0].arrow_glyph(), "▲");
    assert_eq!(w_deltas[1].delta_kind(), StatDeltaKind::Worse);
    assert_eq!(w_deltas[1].color_hex, COMPARE_WORSE_HEX);
    assert_eq!(w_deltas[1].arrow_glyph(), "▼");
    assert_eq!(w_deltas[2].delta_kind(), StatDeltaKind::Equal);
    assert_eq!(w_deltas[2].color_hex, COMPARE_EQUAL_HEX);
    assert_eq!(w_deltas[3].delta_kind(), StatDeltaKind::Better);
    assert_eq!(w_deltas[4].delta_kind(), StatDeltaKind::Worse);

    // Shield stat delta comparison: Recharge Delay MUST be inverted (lower delay = Better).
    let mut candidate_shield = tpl_card.clone();
    candidate_shield.id = 20;
    candidate_shield.is_weapon = false;
    candidate_shield.monetary_value = 500;
    candidate_shield.stats = vec![
        clone_stat(&tpl_stat, "shield_capacity", "Capacity", 600.0, Some(true)),
        clone_stat(&tpl_stat, "shield_recharge_rate", "Recharge Rate", 90.0, Some(true)),
        clone_stat(&tpl_stat, "shield_recharge_delay", "Recharge Delay", 2.1, Some(false)),
    ];

    let mut equipped_shield = tpl_card.clone();
    equipped_shield.id = 21;
    equipped_shield.is_weapon = false;
    equipped_shield.stats = vec![
        clone_stat(&tpl_stat, "shield_capacity", "Capacity", 450.0, Some(true)),
        clone_stat(&tpl_stat, "shield_recharge_rate", "Recharge Rate", 110.0, Some(true)),
        clone_stat(&tpl_stat, "shield_recharge_delay", "Recharge Delay", 3.4, Some(false)),
    ];
    let s_deltas = build_side_by_side_compare_deltas(&candidate_shield, &equipped_shield);
    assert_eq!(s_deltas[0].kind, CompareStatKind::ShieldCapacity);
    assert_eq!(s_deltas[0].delta_kind(), StatDeltaKind::Better);
    assert_eq!(s_deltas[1].kind, CompareStatKind::ShieldRechargeRate);
    assert_eq!(s_deltas[1].delta_kind(), StatDeltaKind::Worse);
    assert_eq!(s_deltas[2].kind, CompareStatKind::ShieldRechargeDelay);
    assert_eq!(s_deltas[2].delta_kind(), StatDeltaKind::Better);
    assert!(s_deltas[2].raw_delta < 0.0);

    // Grenade stat delta comparison: Damage, BlastRadius, FuseTime (lower fuse = Better, UNVERIFIED).
    let mut candidate_grenade = tpl_card.clone();
    candidate_grenade.id = 30;
    candidate_grenade.is_weapon = false;
    candidate_grenade.stats = vec![
        clone_stat(&tpl_stat, "grenade_damage", "Damage", 220.0, Some(true)),
        clone_stat(&tpl_stat, "blast_radius", "Blast Radius", 480.0, Some(true)),
        clone_stat(&tpl_stat, "fuse_time", "Fuse Time", 1.2, Some(false)),
    ];

    let mut equipped_grenade = tpl_card;
    equipped_grenade.id = 31;
    equipped_grenade.is_weapon = false;
    equipped_grenade.stats = vec![
        clone_stat(&tpl_stat, "grenade_damage", "Damage", 180.0, Some(true)),
        clone_stat(&tpl_stat, "blast_radius", "Blast Radius", 520.0, Some(true)),
        clone_stat(&tpl_stat, "fuse_time", "Fuse Time", 2.0, Some(false)),
    ];
    let g_deltas = build_side_by_side_compare_deltas(&candidate_grenade, &equipped_grenade);
    assert_eq!(g_deltas[0].delta_kind(), StatDeltaKind::Better);
    assert_eq!(g_deltas[1].delta_kind(), StatDeltaKind::Worse);
    assert_eq!(g_deltas[2].kind, CompareStatKind::FuseTime);
    assert_eq!(g_deltas[2].delta_kind(), StatDeltaKind::Better);

    // Sort cycling & Equipped-first ordering.
    let cards = vec![candidate_weapon.clone(), equipped_weapon.clone(), candidate_shield.clone()];
    let mut mode = InventorySortMode::Type;
    for _ in 0..InventorySortMode::ALL.len() {
        let sorted = sort_backpack_card_indices(&cards, mode);
        assert_eq!(sorted.len(), cards.len());
        mode = mode.next();
    }
    assert_eq!(mode, InventorySortMode::Type);

    let eq_first = sort_backpack_with_equipped_first(&cards, &[equipped_weapon.id], InventorySortMode::Value);
    assert_eq!(cards[eq_first[0]].id, equipped_weapon.id);

    // Favorite / Trash mutual exclusivity integrity check.
    assert_eq!(validate_mark_badge_integrity(ItemMarkBadge::FavoriteStar), (true, false));
    assert_eq!(validate_mark_badge_integrity(ItemMarkBadge::TrashCross), (false, true));
    assert_eq!(validate_mark_badge_integrity(ItemMarkBadge::None), (false, false));
}

#[test]
fn fast_travel_first_hour_progression_and_glacial_wakeup_guard() {
    // On wake-up in Glacial_P with empty discovered_maps, Glacial_P MUST remain hidden/locked (#1365).
    let wakeup = build_vertical_slice_stations("Glacial_P", &[], &[]);
    let wakeup_travelable = filter_travelable_stations(&wakeup);
    assert!(wakeup_travelable.is_empty());

    let wakeup_groups = group_first_hour_regions(&wakeup);
    assert_eq!(wakeup_groups.len(), FIRST_HOUR_REGION_ORDER.len());
    assert_eq!(wakeup_groups[0].map_stem, "Glacial_P");
    assert!(!wakeup_groups[0].discovered);
    assert!(wakeup_groups[0].is_current);
    assert!(wakeup_groups[0].locked_hint.is_some());

    // Verify all locked hints are non-empty and descriptive.
    for st in &wakeup {
        let status = st.entry.destination_status(st.discovered, st.send_only);
        assert!(matches!(
            status,
            FastTravelDestinationStatus::Locked | FastTravelDestinationStatus::CurrentLocation
        ));
        assert!(!format_locked_destination_hint(st).is_empty());
    }

    // Progressive unlock: SouthernShelf_P -> Ice_P -> Sanctuary_P.
    let mid = build_vertical_slice_stations(
        "SouthernShelf_P",
        &["SouthernShelf_P", "Ice_P"],
        &[],
    );
    let mid_groups = group_first_hour_regions(&mid);
    assert!(!mid_groups[0].discovered); // Glacial_P still undiscovered
    assert!(mid_groups[1].discovered); // Southern Shelf unlocked
    assert!(mid_groups[1].locked_hint.is_none());
    assert!(mid_groups[2].discovered); // Three Horns - Divide unlocked
    assert!(mid_groups[2].locked_hint.is_none());
    assert!(!mid_groups[3].discovered); // Sanctuary not yet unlocked
    assert!(mid_groups[3].locked_hint.is_some());

    // Full First-Hour unlock including Sanctuary.
    let full = build_vertical_slice_stations(
        "Sanctuary_P",
        &["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"],
        &[],
    );
    let full_groups = group_first_hour_regions(&full);
    assert!(full_groups.iter().all(|g| g.discovered && g.locked_hint.is_none()));
    assert_eq!(filter_travelable_stations(&full).len(), 4);
}
