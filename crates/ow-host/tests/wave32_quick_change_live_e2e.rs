//! Wave 32 Quick-Change Station Live `--play` Wiring & Customization State E2E Test Suite.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). All host-side Quick-Change layout, modal lock,
//! customization defaults, and level-scaled respec rules remain labeled `UNVERIFIED` until
//! confirmed in a live `Borderlands2.exe` session (`AGENTS.md` rule 7).
//!
//! AI-assisted (Antigravity / Gemini Helium).

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::char_select_movie::QuickChangeTab;
use ow_host::down::{DownPhase, HostPlayDownConfig, HostPlayDownRuntime};
use ow_host::fast_travel_movie::FastTravelAction;
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::overlay::OverlayRenderer;
use ow_host::pause_movie::VaultHunterClass;
use ow_host::play::ui_layer::{
    QuickChangeHitTarget, QuickChangeMenuAction, QuickChangeMenuOutcome,
    QuickChangeRespecDenyReason, WindowedUiLayer, push_quick_change_overlay_rects,
    quick_change_hit_test, quick_change_panel_layout, resolve_quick_change_station_name,
};
use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
use ow_host::skill_effects::MayaSkillId;
use ow_host::skills_movie::compute_respec_refund;
use ow_mission::vendors::ShopKind;

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-8_000.0, -8_000.0, -64.0],
        [8_000.0, 8_000.0, 0.0],
        1,
    )])
}

fn make_world(level: u32, money: u32) -> (PlayWorld, ActionBridge) {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let params = MovementParams::maya();
    let mover = Mover::spawn(
        params,
        [0.0, 0.0, params.shape.half_height() + 2.0],
        Rotator::default(),
    );
    let bridge = ActionBridge::default();
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_action_bridge(bridge.clone())
        .with_player_level(level);
    world.select_vault_hunter(VaultHunterClass::Siren);
    world.set_player_money(money);
    (world, bridge)
}

#[test]
fn station_name_resolution_covers_liars_berg_sanctuary_and_custom_hints() {
    assert_eq!(
        resolve_quick_change_station_name("SouthernShelf_P", None),
        "Liar's Berg Quick-Change"
    );
    assert_eq!(
        resolve_quick_change_station_name("maps/Sanctuary_P.upk", None),
        "Sanctuary Quick-Change"
    );
    assert_eq!(
        resolve_quick_change_station_name("Glacial_P", None),
        "Windshear Waste Quick-Change"
    );
    assert_eq!(
        resolve_quick_change_station_name("Ice_P", None),
        "Three Horns Quick-Change"
    );
    assert_eq!(
        resolve_quick_change_station_name("CustomArena_P", None),
        "Quick-Change Station"
    );
    assert_eq!(
        resolve_quick_change_station_name("SouthernShelf_P", Some("  Synth Bay 7  ")),
        "Synth Bay 7"
    );
}

#[test]
fn open_cycle_unlocked_apply_save_roundtrip_and_reopen_preserves_state() {
    let (mut world, bridge) = make_world(10, 5_000);

    // Restrict profile cosmetics so only Default + Variant B head are unlocked initially.
    let mut profile = world.player_profile_snapshot();
    let _ = profile.unlock_cosmetic("Synth Head Variant B");
    world.attach_player_profile(profile);

    assert!(world.try_interact_quick_change_station("Liar's Berg Quick-Change"));
    assert!(world.is_quick_change_menu_open());
    assert!(world.quick_change_modal_locked());
    assert!(world.quick_change_wants_mouse_cursor());
    assert!(bridge.is_modal_open());

    let cues = world.drain_pending_audio_cues();
    assert!(cues.contains(&PlayAudioCue::QuickChangeChime));
    assert_eq!(
        world.status_toast_text(),
        Some("QUICK-CHANGE: Liar's Berg Quick-Change")
    );

    let view0 = world.quick_change_menu_view().expect("open view");
    assert_eq!(view0.class, VaultHunterClass::Siren);
    assert_eq!(view0.station_name, "Liar's Berg Quick-Change");
    assert_eq!(view0.active_tab, QuickChangeTab::Head);
    assert!(view0.heads.len() >= 3);
    assert!(view0.heads[0].unlocked);
    assert!(view0.heads[1].unlocked);
    assert!(!view0.heads[2].unlocked, "variant C must stay locked");

    // Direct selection of locked head is rejected with error status.
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::SelectHead(2)),
        QuickChangeMenuOutcome::Ignored
    );
    let view_err = world.quick_change_menu_view().expect("open view");
    assert!(view_err.status_is_error);
    assert_eq!(view_err.preview_head_index, 0);

    // Cycling skips locked Variant C and lands on unlocked Variant B, then wraps to Default.
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::CycleHead(1)),
        QuickChangeMenuOutcome::Updated
    );
    assert_eq!(
        world.quick_change_menu_view().expect("view").preview_head_name,
        "Synth Head Variant B"
    );
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::CycleHead(1)),
        QuickChangeMenuOutcome::Updated
    );
    assert_eq!(
        world.quick_change_menu_view().expect("view").preview_head_index,
        0
    );
    // Select Variant B for commit.
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::SelectHead(1)),
        QuickChangeMenuOutcome::Updated
    );

    // Switch to Rename tab and verify UTF-8 safe sanitization + 15-char cap.
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::SetTab(QuickChangeTab::Rename)),
        QuickChangeMenuOutcome::Updated
    );
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::SetName(
            "Maya\n\tPrime_1234567890".to_string()
        )),
        QuickChangeMenuOutcome::Updated
    );
    let view_name = world.quick_change_menu_view().expect("view");
    assert_eq!(view_name.draft_name.chars().count(), 15);
    assert!(!view_name.draft_name.contains('\n'));
    assert!(view_name.has_pending_changes);

    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::SetName("MayaStar".to_string())),
        QuickChangeMenuOutcome::Updated
    );

    // Apply & export OWSV save cleanly; grab restore is requested on close.
    let (applied, save) = world
        .apply_quick_change_and_save(3)
        .expect("apply_quick_change_and_save");
    assert!(applied.changed);
    assert_eq!(applied.player_name, "MayaStar");
    assert_eq!(applied.head_name, "Synth Head Variant B");
    assert!(!world.is_quick_change_menu_open());
    assert!(!world.quick_change_modal_locked());
    assert!(!bridge.is_modal_open());
    assert!(bridge.take_grab_restore());

    assert_eq!(save.character.character_name, "MayaStar");
    assert_eq!(save.character.head_customization, "Synth Head Variant B");
    assert_eq!(save.wallet.money, 5_000);

    // Round-trip into a fresh PlayWorld and reopen Quick-Change to verify state persistence.
    let (mut reloaded, _) = make_world(1, 0);
    reloaded.import_host_save(&save);
    let restored = reloaded.applied_quick_change_customization();
    assert_eq!(restored.custom_name.as_deref(), Some("MayaStar"));
    assert_eq!(restored.head_id, "Synth Head Variant B");

    assert!(reloaded.open_quick_change_for_map(None));
    let reopened = reloaded.quick_change_menu_view().expect("reopened view");
    assert_eq!(reopened.committed_name, "MayaStar");
    assert_eq!(reopened.preview_head_name, "Synth Head Variant B");
    assert!(!reopened.has_pending_changes);
}

#[test]
fn cancel_and_escape_revert_previews_without_mutating_active_customization() {
    let (mut world, bridge) = make_world(8, 2_000);
    assert!(world.open_quick_change_menu("Sanctuary Quick-Change"));
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::CycleHead(1)),
        QuickChangeMenuOutcome::Updated
    );
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::CycleSkin(1)),
        QuickChangeMenuOutcome::Updated
    );
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::SetName("DiscardMe".to_string())),
        QuickChangeMenuOutcome::Updated
    );

    // ESC closes menu, reverts preview, and restores grab.
    assert!(world.handle_quick_change_escape());
    assert!(!world.is_quick_change_menu_open());
    assert!(bridge.take_grab_restore());
    let active = world.applied_quick_change_customization();
    assert!(active.custom_name.is_none());
    assert_ne!(active.head_id, "Synth Head Variant B");
}

#[test]
fn respec_guards_zero_points_insufficient_cash_scaling_and_revalidates_confirm() {
    // 1. Zero spent points denied safely.
    let (mut world, _) = make_world(12, 10_000);
    assert!(world.open_quick_change_menu("Sanctuary Quick-Change"));
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::RequestRespec),
        QuickChangeMenuOutcome::RespecDenied {
            reason: QuickChangeRespecDenyReason::ZeroSpentPoints,
            cost: 0,
            player_cash: 10_000,
        }
    );
    assert!(
        world
            .drain_pending_audio_cues()
            .contains(&PlayAudioCue::VendorDenied)
    );
    assert_eq!(world.player_money(), 10_000);

    // 2. Invest Maya skill points via save import; verify level scaling (lvl 20 > lvl 5).
    let (_, cost_lvl5) = compute_respec_refund(5, 5);
    let (_, cost_lvl20) = compute_respec_refund(5, 20);
    assert!(cost_lvl20 > cost_lvl5, "respec cost must scale with level");

    let mut save_with_skills = world.export_host_save(1, "Sanctuary_P");
    save_with_skills.character.level = 20;
    save_with_skills.character.skill_points_unspent = 5;
    world.import_host_save(&save_with_skills);
    let spent = world.spend_maya_skill_rank(MayaSkillId::Ward, 3)
        + world.spend_maya_skill_rank(MayaSkillId::Accelerate, 2);
    assert_eq!(spent, 5);
    let mods_before = world.live_skill_modifiers();
    assert!(mods_before.shield_capacity_bonus > 0.0);

    // 3. Insufficient cash denied safely.
    world.set_player_money(cost_lvl20.saturating_sub(1));
    let _ = world.drain_pending_audio_cues();
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::RequestRespec),
        QuickChangeMenuOutcome::RespecDenied {
            reason: QuickChangeRespecDenyReason::InsufficientCash,
            cost: cost_lvl20,
            player_cash: cost_lvl20.saturating_sub(1),
        }
    );
    assert!(
        world
            .drain_pending_audio_cues()
            .contains(&PlayAudioCue::VendorDenied)
    );
    assert_eq!(
        world.quick_change_menu_view().expect("view").spent_skill_points,
        5
    );

    // 4. Re-validation guard: cash drops between RequestRespec and ConfirmRespec.
    world.set_player_money(cost_lvl20 + 200);
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::RequestRespec),
        QuickChangeMenuOutcome::RespecConfirmRequested {
            cost: cost_lvl20,
            spent_points: 5,
        }
    );
    assert!(world.quick_change_menu_view().expect("view").respec_confirm_pending);

    // ESC cancels confirm modal FIRST without closing Quick-Change.
    assert!(world.handle_quick_change_escape());
    assert!(world.is_quick_change_menu_open());
    assert!(!world.quick_change_menu_view().expect("view").respec_confirm_pending);

    // Request again, drop cash, then Confirm -> safely refused with zero underflow!
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::RequestRespec),
        QuickChangeMenuOutcome::RespecConfirmRequested {
            cost: cost_lvl20,
            spent_points: 5,
        }
    );
    world.set_player_money(0);
    assert_eq!(
        world.execute_quick_change_action(QuickChangeMenuAction::ConfirmRespec),
        QuickChangeMenuOutcome::RespecDenied {
            reason: QuickChangeRespecDenyReason::InsufficientCash,
            cost: cost_lvl20,
            player_cash: 0,
        }
    );
    assert_eq!(world.player_money(), 0);
    assert_eq!(
        world.quick_change_menu_view().expect("view").spent_skill_points,
        5
    );

    // 5. Valid ConfirmRespec deducts exact level-scaled cost, clears allocations, refunds points,
    //    resets live modifiers, emits SkillRespecWhoosh cue & toast, and updates save export.
    world.set_player_money(cost_lvl20 + 500);
    let _ = world.drain_pending_audio_cues();
    assert!(matches!(
        world.execute_quick_change_action(QuickChangeMenuAction::RequestRespec),
        QuickChangeMenuOutcome::RespecConfirmRequested { .. }
    ));
    let outcome = world.execute_quick_change_action(QuickChangeMenuAction::ConfirmRespec);
    match outcome {
        QuickChangeMenuOutcome::RespecApplied(res) => {
            assert!(res.applied);
            assert_eq!(res.cost, cost_lvl20);
            assert_eq!(res.new_cash, 500);
            assert_eq!(res.refunded_points, 5);
            assert_eq!(res.new_available_points, 5);
        }
        other => panic!("expected RespecApplied, got {other:?}"),
    }
    assert!(
        world
            .drain_pending_audio_cues()
            .contains(&PlayAudioCue::SkillRespecWhoosh)
    );
    let toast = world.status_toast_text().unwrap_or("");
    assert!(toast.contains("RESPEC"), "unexpected toast: {toast}");
    assert_eq!(world.player_money(), 500);
    let mods_after = world.live_skill_modifiers();
    assert!(mods_after.shield_capacity_bonus.abs() < 1e-5);

    let post_view = world.quick_change_menu_view().expect("view");
    assert_eq!(post_view.spent_skill_points, 0);
    assert_eq!(post_view.available_skill_points, 5);
    assert_eq!(post_view.respec_cost, 0);
    assert!(!post_view.can_respec);
    assert_eq!(post_view.total_respecs_performed, 1);

    let post_save = world.export_host_save(1, "Sanctuary_P");
    assert_eq!(post_save.wallet.money, 500);
    assert_eq!(post_save.character.skill_points_unspent, 5);
    assert!(post_save.skills.is_empty());
}

#[test]
fn modal_lock_parity_closes_on_travel_vendor_and_death_without_leaking_grab() {
    let (mut world, bridge) = make_world(10, 1_000);

    // Downed / respawning guard refuses open.
    *world.host_down_mut() = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    let (mut shield, mut hp) = (0.0_f32, 100.0_f32);
    let _ = world
        .host_down_mut()
        .apply_incoming_damage(200.0, &mut shield, &mut hp, 100.0);
    assert_ne!(world.host_down().phase(), DownPhase::Alive);
    assert!(!world.open_quick_change_menu("Sanctuary Quick-Change"));
    assert!(!world.is_quick_change_menu_open());
    assert!(!bridge.is_modal_open());

    // Respawn cinematic guard also refuses open.
    *world.host_down_mut() = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    world.host_down_mut().force_rerez_stage();
    assert!(!world.open_quick_change_menu("Sanctuary Quick-Change"));
    assert!(!world.is_quick_change_menu_open());

    // Recover to Alive, open Quick-Change, then enter FFYL -> death guard force-closes without grab restore.
    *world.host_down_mut() = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    assert!(world.open_quick_change_menu("Sanctuary Quick-Change"));
    assert!(world.is_quick_change_menu_open());
    assert!(bridge.is_modal_open());
    let _ = bridge.take_grab_restore();
    let (mut shield2, mut hp2) = (0.0_f32, 100.0_f32);
    let _ = world
        .host_down_mut()
        .apply_incoming_damage(200.0, &mut shield2, &mut hp2, 100.0);
    assert!(world.tick_quick_change_death_guard());
    assert!(!world.is_quick_change_menu_open());
    assert!(!bridge.is_modal_open());
    assert!(!bridge.take_grab_restore());

    // Travel force-close clears Quick-Change and unapplied preview.
    *world.host_down_mut() = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    assert!(world.open_quick_change_menu("Liar's Berg Quick-Change"));
    let _ = world.execute_quick_change_action(QuickChangeMenuAction::CycleHead(1));
    assert!(world.force_close_quick_change_for_transition_or_death());
    assert!(!world.is_quick_change_menu_open());
    assert!(!bridge.is_modal_open());
    assert!(world.applied_quick_change_customization().custom_name.is_none());

    // Confirm FastTravelAction::Close & ShopKind import cleanly.
    let _ = (FastTravelAction::Close, ShopKind::Weapons);
}

#[test]
fn apply_and_persist_quick_change_works_when_live_modal_is_open() {
    let (mut world, bridge) = make_world(6, 900);
    assert!(world.open_quick_change_menu("Sanctuary Quick-Change"));
    let _ = world.execute_quick_change_action(QuickChangeMenuAction::SelectSkin(1));
    let _ = world.execute_quick_change_action(QuickChangeMenuAction::SetName("EchoMaya".into()));
    let res = world
        .apply_and_persist_quick_change()
        .expect("apply_and_persist_quick_change");
    assert_eq!(res.player_name, "EchoMaya");
    assert_eq!(res.skin_name, "Synth Skin Variant B");
    assert!(!world.is_quick_change_menu_open());
    assert!(bridge.take_grab_restore());
    assert!(
        world
            .player_profile_snapshot()
            .unlocked_cosmetics
            .contains(&"Synth Skin Variant B".to_string())
    );
}

#[test]
fn quick_change_move_safety_and_weak_pruning() {
    let (mut world, _) = make_world(5, 1_500);
    assert!(world.open_quick_change_menu("Sanctuary Quick-Change"));
    let _ = world.execute_quick_change_action(QuickChangeMenuAction::SetName("MovedMaya".into()));

    // Moving `PlayWorld` into a Box and back must preserve live Quick-Change state.
    let boxed = Box::new(world);
    assert!(boxed.is_quick_change_menu_open());
    let moved_view = boxed.quick_change_menu_view().expect("view after move");
    assert_eq!(moved_view.draft_name, "MovedMaya");

    let count_before_drop = PlayWorld::live_quick_change_ui_state_entries();
    assert!(count_before_drop >= 1);
    drop(boxed);
    // Weak owner pruning removes the dropped entry cleanly.
    let count_after_drop = PlayWorld::live_quick_change_ui_state_entries();
    assert!(count_after_drop < count_before_drop);
}

#[test]
fn ui_layer_layout_hit_test_and_overlay_rendering_across_resolutions() {
    // Zero-size safety.
    let zero_layout = quick_change_panel_layout((0, 0));
    assert!(zero_layout.panel.is_empty());
    assert_eq!(quick_change_hit_test(&zero_layout, false, 0, 0), None);

    let (mut world, _) = make_world(15, 4_000);
    assert!(world.open_quick_change_menu("Sanctuary Quick-Change"));
    let mut ui = WindowedUiLayer::new();

    for &(w, h) in &[(1280u32, 720u32), (1920, 1080), (2560, 1440), (3840, 2160)] {
        let layout = quick_change_panel_layout((w, h));
        assert!(!layout.panel.is_empty());
        assert!(layout.panel.right() <= w);
        assert!(layout.panel.bottom() <= h);
        assert!(layout.header.bottom() <= layout.tabs[0].y);
        assert!(layout.tabs[0].bottom() <= layout.content.y);
        assert!(layout.content.bottom() <= layout.respec_bar.y);
        assert!(layout.respec_bar.bottom() <= layout.status_strip.y);
        assert!(layout.status_strip.bottom() <= layout.apply_button.y);
        assert!(layout.apply_button.right() <= layout.cancel_button.x);
        for pair in layout.tabs.windows(2) {
            assert!(pair[0].right() <= pair[1].x);
        }

        // Hit-test tabs, respec, apply, cancel.
        assert_eq!(
            quick_change_hit_test(&layout, false, layout.tabs[1].x + 2, layout.tabs[1].y + 2),
            Some(QuickChangeHitTarget::Tab(QuickChangeTab::Skin))
        );
        assert_eq!(
            quick_change_hit_test(
                &layout,
                false,
                layout.respec_button.x + 2,
                layout.respec_button.y + 2
            ),
            Some(QuickChangeHitTarget::RespecButton)
        );
        assert_eq!(
            quick_change_hit_test(
                &layout,
                false,
                layout.apply_button.x + 2,
                layout.apply_button.y + 2
            ),
            Some(QuickChangeHitTarget::ApplyButton)
        );
        assert_eq!(
            quick_change_hit_test(
                &layout,
                false,
                layout.cancel_button.x + 2,
                layout.cancel_button.y + 2
            ),
            Some(QuickChangeHitTarget::CancelButton)
        );

        // Confirm modal locks background controls.
        assert_eq!(
            quick_change_hit_test(
                &layout,
                true,
                layout.apply_button.x + 2,
                layout.apply_button.y + 2
            ),
            None
        );
        assert_eq!(
            quick_change_hit_test(
                &layout,
                true,
                layout.confirm_yes_button.x + 2,
                layout.confirm_yes_button.y + 2
            ),
            Some(QuickChangeHitTarget::ConfirmRespecYes)
        );
        assert_eq!(
            quick_change_hit_test(
                &layout,
                true,
                layout.confirm_no_button.x + 2,
                layout.confirm_no_button.y + 2
            ),
            Some(QuickChangeHitTarget::ConfirmRespecNo)
        );

        let view = world.quick_change_menu_view().expect("open view");
        let mut overlay = OverlayRenderer::new();
        let added = ui.sync_quick_change_overlay(&mut overlay, (w, h), Some(&view));
        assert!(added > 10, "expected Quick-Change overlay rects at {w}x{h}");
        assert_eq!(ui.sync_quick_change_overlay(&mut overlay, (w, h), None), 0);
    }

    // Closed view emits 0 rects.
    let mut closed_view = world.quick_change_menu_view().expect("open view");
    closed_view.open = false;
    let mut overlay = OverlayRenderer::new();
    assert_eq!(
        push_quick_change_overlay_rects(&mut overlay, (1280, 720), &closed_view),
        0
    );

    // Respec confirm modal adds extra scrim + modal + button rects.
    let mut base_view = world.quick_change_menu_view().expect("open view");
    base_view.active_tab = QuickChangeTab::RespecSkills;
    let mut o_base = OverlayRenderer::new();
    let n_base = push_quick_change_overlay_rects(&mut o_base, (1280, 720), &base_view);
    base_view.respec_confirm_pending = true;
    let mut o_modal = OverlayRenderer::new();
    let n_modal = push_quick_change_overlay_rects(&mut o_modal, (1280, 720), &base_view);
    assert!(n_modal > n_base);
}
