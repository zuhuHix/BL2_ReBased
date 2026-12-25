//! Synthetic E2E verification for Wave 3 menus, first-hour item cards, compare arrows,
//! 3D thumbnail pose/orbit safety, and resolution-independent pointer hit-testing.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium). All fixtures are purely synthetic
//! (`AGENTS.md` rule 9).

use ow_host::inventory::{
    CompareArrow, GearItem, GearSlotKind, GearStatRow, InventoryPanelFocus, InventoryState,
};
use ow_host::inventory_movie::{
    InventoryVisualLayout, STATUS_MENU_STAGE_HEIGHT, STATUS_MENU_STAGE_WIDTH,
};
use ow_host::inventory_scene::InspectOrbitController;
use ow_host::inventory_thumbs::WeaponThumbPose;
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::play::{
    INVENTORY_CLOSE_TWEEN_SECS, INVENTORY_OPEN_TWEEN_SECS, InventoryHit, InventoryPointerState,
    InventoryPresentationController, hit_test_inventory, normalize_pointer_to_stage,
};
use ow_host::weapon::WeaponStats;

fn synth_weapon(
    name: &str,
    manufacturer: &str,
    family: WeaponFamily,
    damage: f64,
    fire_interval: f64,
    reload_time: f64,
    clip_size: i32,
    spread_deg: f64,
    element: Option<&str>,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, fire_interval, None, Some(10000.0));
    stats.reload_time = Some(reload_time);
    stats.clip_size = Some(clip_size);
    stats.spread_degrees = spread_deg;
    let mut slot = LoadoutSlot::new(
        name.to_string(),
        manufacturer.to_string(),
        family,
        "Uncommon".to_string(),
        4,
        stats,
        GestaltParts::default(),
    );
    slot.card_element = element.map(str::to_string);
    slot
}

fn synth_gear(
    id: u64,
    slot: GearSlotKind,
    title: &str,
    manufacturer: &str,
    stats: Vec<GearStatRow>,
    element: Option<&str>,
) -> GearItem {
    GearItem::new(
        id,
        slot,
        title.to_string(),
        manufacturer.to_string(),
        "Rare".to_string(),
        4,
        120,
        stats,
        Some("Synthetic test flavor.".to_string()),
    )
    .with_element(element.map(str::to_string))
}

#[test]
fn first_hour_gear_compare_arrows_lower_is_better_for_delay_and_fuse() {
    let mut inv = InventoryState::new();
    let eq_shield = synth_gear(
        1,
        GearSlotKind::Shield,
        "Starter Shield",
        "Pangolin",
        vec![
            GearStatRow::new("capacity", "Capacity", 65.0, "65", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", 12.0, "12", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", 3.8, "3.8", 1, Some(false)),
        ],
        None,
    );
    let eq_grenade = synth_gear(
        2,
        GearSlotKind::GrenadeMod,
        "Basic Lobbed Grenade",
        "Vladof",
        vec![
            GearStatRow::new("damage", "Grenade Damage", 110.0, "110", 0, Some(true)),
            GearStatRow::new("blastradius", "Blast Radius", 400.0, "400", 0, Some(true)),
            GearStatRow::new("fusetime", "Fuse Time", 2.0, "2.0", 1, Some(false)),
        ],
        Some("fire"),
    );
    let eq_com = synth_gear(
        3,
        GearSlotKind::ClassMod,
        "Matriarch",
        "Maliwan",
        vec![GearStatRow::new("smgdamage", "SMG Damage", 12.0, "+12%", 0, Some(true))],
        None,
    );
    let eq_relic = synth_gear(
        4,
        GearSlotKind::Relic,
        "Vitality Relic",
        "Eridian",
        vec![GearStatRow::new("maxhealth", "Max Health", 10.0, "+10%", 0, Some(true))],
        None,
    );
    inv.equipped_gear = [Some(eq_shield), Some(eq_grenade), Some(eq_com), Some(eq_relic)];

    let bp_shield = synth_gear(
        10,
        GearSlotKind::Shield,
        "Fast Recharge Shield",
        "Tediore",
        vec![
            GearStatRow::new("capacity", "Capacity", 90.0, "90", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", 10.0, "10", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", 2.2, "2.2", 1, Some(false)),
        ],
        None,
    );
    let bp_grenade = synth_gear(
        11,
        GearSlotKind::GrenadeMod,
        "MIRV Grenade",
        "Torgue",
        vec![
            GearStatRow::new("damage", "Grenade Damage", 180.0, "180", 0, Some(true)),
            GearStatRow::new("blastradius", "Blast Radius", 400.0, "400", 0, Some(true)),
            GearStatRow::new("fusetime", "Fuse Time", 1.2, "1.2", 1, Some(false)),
        ],
        Some("explosive"),
    );
    let bp_shield_id = inv.add_gear_to_backpack(bp_shield).expect("add shield");
    let bp_grenade_id = inv.add_gear_to_backpack(bp_grenade).expect("add grenade");
    let _ = inv.open(Some(0));

    let loadout = PlayLoadout::new(vec![synth_weapon(
        "Hornet",
        "Dahl",
        WeaponFamily::Pistol,
        24.0,
        0.2,
        1.6,
        18,
        1.5,
        Some("corrosive"),
    )]);

    // Focus backpack and inspect shield compare arrows against equipped Starter Shield.
    inv.focus = InventoryPanelFocus::Backpack;
    let ammo = [50; 6];
    let caps = [100; 6];
    let view = inv
        .build_overlay_view(Some(&loadout), 500, 10, 4, &ammo, &caps)
        .expect("overlay view");
    let shield_row = view
        .backpack_rows
        .iter()
        .position(|r| r.id == bp_shield_id)
        .expect("shield row present");
    inv.backpack_cursor = shield_row;
    let view = inv
        .build_overlay_view(Some(&loadout), 500, 10, 4, &ammo, &caps)
        .expect("overlay view");
    let card = view.selected_card.as_ref().expect("shield card");
    let dir_of = |key: &str| {
        card.stats
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.compare)
            .unwrap_or(CompareArrow::None)
    };
    assert_eq!(card.manufacturer, "Tediore");
    assert_eq!(dir_of("capacity"), CompareArrow::Better);
    assert_eq!(dir_of("rechargerate"), CompareArrow::Worse);
    // Lower Recharge Delay (2.2 < 3.8) MUST be Better (green up arrow).
    assert_eq!(dir_of("rechargedelay"), CompareArrow::Better);

    // Inspect backpack MIRV grenade compare arrows against equipped grenade.
    let grenade_row = view
        .backpack_rows
        .iter()
        .position(|r| r.id == bp_grenade_id)
        .expect("grenade row present");
    inv.backpack_cursor = grenade_row;
    let view = inv
        .build_overlay_view(Some(&loadout), 500, 10, 4, &ammo, &caps)
        .expect("overlay view");
    let gcard = view.selected_card.as_ref().expect("grenade card");
    let gdir_of = |key: &str| {
        gcard
            .stats
            .iter()
            .find(|s| s.key == key)
            .map(|s| s.compare)
            .unwrap_or(CompareArrow::None)
    };
    assert_eq!(gcard.manufacturer, "Torgue");
    assert_eq!(gcard.element.as_deref(), Some("explosive"));
    assert_eq!(gdir_of("damage"), CompareArrow::Better);
    assert_eq!(gdir_of("blastradius"), CompareArrow::Equal);
    // Lower Fuse Time (1.2 < 2.0) MUST be Better (green up arrow).
    assert_eq!(gdir_of("fusetime"), CompareArrow::Better);
}

#[test]
fn pointer_normalization_and_hidden_tab_rejection_across_four_resolutions() {
    let resolutions = [(1280u32, 720u32), (1920, 1080), (2560, 1440), (3840, 2160)];
    let mut inv = InventoryState::new();
    let _ = inv.open(Some(0));
    let ammo = [0; 6];
    let caps = [100; 6];
    let view = inv
        .build_overlay_view(None, 0, 0, 4, &ammo, &caps)
        .expect("overlay view");

    let mut layout = InventoryVisualLayout::default();
    layout.close_button_rect = Some([1180.0, 24.0, 1244.0, 64.0]);
    layout.nav_tab_rects[0] = Some([220.0, 28.0, 340.0, 68.0]);
    // Collapsed / hidden tab rect (zero area) must never register phantom clicks.
    layout.nav_tab_rects[1] = Some([400.0, 48.0, 400.0, 48.0]);
    layout.sort_button_rect = Some([600.0, 96.0, 720.0, 126.0]);

    for (w, h) in resolutions {
        let sx_of =
            |stage_x: f32| (f64::from(stage_x) / f64::from(STATUS_MENU_STAGE_WIDTH)) * f64::from(w);
        let sy_of =
            |stage_y: f32| (f64::from(stage_y) / f64::from(STATUS_MENU_STAGE_HEIGHT)) * f64::from(h);

        let close_pos =
            normalize_pointer_to_stage((sx_of(1210.0), sy_of(44.0)), (w, h)).expect("stage pos");
        assert_eq!(
            hit_test_inventory(close_pos.0, close_pos.1, &layout, &view),
            Some(InventoryHit::CloseButton),
            "resolution {w}x{h}"
        );

        let tab0_pos =
            normalize_pointer_to_stage((sx_of(280.0), sy_of(48.0)), (w, h)).expect("stage pos");
        assert_eq!(
            hit_test_inventory(tab0_pos.0, tab0_pos.1, &layout, &view),
            Some(InventoryHit::NavTab(0)),
            "resolution {w}x{h}"
        );

        // Zero-area hidden tab at (400, 48) must NOT be hit.
        let hidden_pos =
            normalize_pointer_to_stage((sx_of(400.0), sy_of(48.0)), (w, h)).expect("stage pos");
        assert_eq!(
            hit_test_inventory(hidden_pos.0, hidden_pos.1, &layout, &view),
            None,
            "zero-area hidden tab must not register phantom clicks at {w}x{h}"
        );

        let sort_pos =
            normalize_pointer_to_stage((sx_of(660.0), sy_of(110.0)), (w, h)).expect("stage pos");
        assert_eq!(
            hit_test_inventory(sort_pos.0, sort_pos.1, &layout, &view),
            Some(InventoryHit::SortButton),
            "resolution {w}x{h}"
        );
    }

    // Degenerate zero viewport / NaN coords must safely return None.
    assert_eq!(normalize_pointer_to_stage((100.0, 100.0), (0, 720)), None);
    assert_eq!(normalize_pointer_to_stage((f64::NAN, 100.0), (1920, 1080)), None);

    // Wheel scroll maps cleanly.
    let mut ptr = InventoryPointerState::default();
    assert!(!ptr.on_wheel(1.0, &view).commands.is_empty());
    assert!(!ptr.on_wheel(-1.0, &view).commands.is_empty());
}

#[test]
fn weapon_thumb_poses_and_inspect_orbit_bounds_safety() {
    for fam in WeaponFamily::ALL {
        let pose = WeaponThumbPose::for_family(fam);
        assert!(pose.cam_yaw_deg.is_finite());
        assert!(pose.cam_pitch_deg.is_finite());
        assert!(pose.nose_up_deg.is_finite());
        assert!(pose.fill_x > 0.0 && pose.fill_x <= 1.0);
        assert!(pose.fill_y > 0.0 && pose.fill_y <= 1.0);
    }

    // Orbit controller clamping & NaN safety.
    let mut orbit = InspectOrbitController::new();
    orbit.apply_drag_delta(f32::NAN, f32::INFINITY, 0.016);
    assert!(orbit.yaw_deg().is_finite() && orbit.pitch_deg().is_finite());
    orbit.apply_drag_delta(500.0, 5000.0, 0.016);
    assert!(orbit.pitch_deg() <= 70.0 && orbit.pitch_deg() >= -70.0);
    orbit.apply_zoom_delta(100.0);
    orbit.step(1.0);
    assert!(orbit.zoom() <= 2.21 && orbit.zoom() >= 0.54);
}

#[test]
fn inventory_presentation_controller_open_close_tween_restores_cleanly() {
    let mut inv = InventoryState::new();
    let _ = inv.open(Some(0));
    let ammo = [0; 6];
    let caps = [100; 6];
    let view = inv
        .build_overlay_view(None, 0, 0, 4, &ammo, &caps)
        .expect("overlay view");
    let mut ctrl = InventoryPresentationController::default();
    assert_eq!(ctrl.transition_t(), 0.0);

    // Step open beyond open tween duration.
    let open_steps = ((INVENTORY_OPEN_TWEEN_SECS / 0.04).ceil() as usize) + 4;
    for _ in 0..open_steps {
        ctrl.step_with_tab(0.04, Some(&view), true, Some((1000.0, 200.0)));
    }
    assert!((ctrl.transition_t() - 1.0).abs() < 1e-4);
    assert!(ctrl.sway_yaw_deg().abs() > 0.0);

    // Switch to non-inventory tab (Skills/Map/Missions) and close cleanly.
    let close_steps = ((INVENTORY_CLOSE_TWEEN_SECS / 0.04).ceil() as usize) + 30;
    for _ in 0..close_steps {
        ctrl.step_with_tab(0.04, None, false, None);
    }
    assert_eq!(ctrl.transition_t(), 0.0);
    assert_eq!(ctrl.sway_yaw_deg(), 0.0);
    assert_eq!(ctrl.sway_pitch_deg(), 0.0);
    assert!(!ctrl.is_closing_fade(false));
}
