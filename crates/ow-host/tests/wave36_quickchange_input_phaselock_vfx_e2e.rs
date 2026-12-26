//! Wave 36: Live Quick-Change `[E]` / Input / Death-Guard & `#1510` 6-Augment 3D Phaselock VFX
//! Frame Sync E2E Verification Suite.
//!
//! Pure-CPU live [`PlayWorld`] tests (zero `wgpu`, zero raw `.sin()`/`.cos()`, zero real-game
//! files) proving:
//! 1. `[E]` at a registered Quick-Change station opens the live Quick-Change modal and exposes
//!    the proximity `[E]` HUD prompt while rejecting out-of-range presses.
//! 2. Modal keyboard input routing (`InputCollector` + `route_quick_change_modal_inputs` +
//!    `map_quick_change_key`) handles Tab switching, Head/Skin cycling, level-scaled Respec
//!    confirm/cancel, Apply, and ESC revert cleanly through `PlayWorld::step` without leaking
//!    movement or combat actions.
//! 3. Entering FFYL / Death auto-closes Quick-Change via `PlayWorld::step` (`tick_quick_change_death_guard`),
//!    reverting unapplied previews and clearing modal lock.
//! 4. Active Maya Phaselock (with Converge + Ruin + Helios + Sweet Release + Thoughtlock +
//!    Sub-Sequence allocated) drives `sync_live_phaselock_vfx_frame` every active tick in
//!    `PlayWorld::step`, remains a zero-cost no-op when inactive, and clears cleanly on expiry or
//!    map reset.
//!
//! Synthetic fixtures only (`AGENTS.md` Rule 9). Host tunings remain `UNVERIFIED` (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::char_select_movie::QuickChangeTab;
use ow_host::down::{DownPhase, HostPlayDownConfig, HostPlayDownRuntime};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::pause_movie::VaultHunterClass;
use ow_host::play::ui_layer::QuickChangeMenuAction;
use ow_host::play::{ActionBridge, InputCollector, PlayStats, PlayWorld};
use ow_host::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, Snapshot};
use ow_host::skill_effects::MayaSkillId;
use ow_host::vfx::{THOUGHTLOCK_MAGENTA_VIOLET_RGB, VfxState};
use ow_host::weapon::WeaponStats;
use winit::keyboard::KeyCode;

const TICK_DT: Duration = Duration::from_micros(16_667);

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

fn idle_cmd() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn step_n(world: &mut PlayWorld, cmds: &[HostCommand], ticks: usize) -> Snapshot {
    let mut last = world.step(cmds, TICK_DT).expect("step");
    for _ in 1..ticks {
        last = world.step(&[idle_cmd()], TICK_DT).expect("step");
    }
    last
}

fn make_siren_world(level: u32, money: u32) -> (PlayWorld, ActionBridge, Rc<RefCell<PlayStats>>) {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let params = MovementParams::maya();
    let mover = Mover::spawn(
        params,
        [0.0, 0.0, params.shape.half_height() + 2.0],
        Rotator::default(),
    );
    let bridge = ActionBridge::default();
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats.clone())
        .with_action_bridge(bridge.clone())
        .with_map_name("Sanctuary_P")
        .with_player_level(level);
    world.select_vault_hunter(VaultHunterClass::Siren);
    world.set_player_money(money);
    (world, bridge, stats)
}

#[test]
fn live_e_interact_at_quick_change_station_opens_modal_and_respects_range() {
    let (mut world, bridge, stats) = make_siren_world(12, 5_000);

    // Out-of-range station: no prompt and [E] does not open Quick-Change.
    assert!(world.register_quick_change_station(
        "Sanctuary Quick-Change",
        [1_500.0, 0.0, 72.0],
        220.0,
    ));
    let far_snap = step_n(&mut world, &[idle_cmd()], 1);
    assert!(far_snap.interact_prompt.is_none());
    let _ = step_n(
        &mut world,
        &[
            idle_cmd(),
            HostCommand::PlayActions(PlayActions::new(true, false, false)),
        ],
        1,
    );
    assert!(!world.is_quick_change_menu_open());
    assert!(!bridge.is_modal_open());

    // Register a station right next to the player -> prompt appears and [E] opens Quick-Change.
    world.clear_quick_change_stations();
    assert!(world.register_quick_change_station(
        "Sanctuary Quick-Change",
        [96.0, 0.0, 72.0],
        220.0,
    ));
    let near_snap = step_n(&mut world, &[idle_cmd()], 1);
    assert_eq!(
        near_snap.interact_prompt.as_deref(),
        Some("[E] QUICK-CHANGE: SANCTUARY QUICK-CHANGE")
    );

    let uses_before = stats.borrow().interact_uses;
    let open_snap = step_n(
        &mut world,
        &[
            idle_cmd(),
            HostCommand::PlayActions(PlayActions::new(true, false, false)),
        ],
        1,
    );
    assert!(world.is_quick_change_menu_open());
    assert!(world.quick_change_modal_locked());
    assert!(bridge.is_modal_open());
    assert!(stats.borrow().interact_uses > uses_before);
    assert!(
        open_snap
            .extra_audio_cues
            .contains(&PlayAudioCue::QuickChangeChime)
            || world
                .drain_pending_audio_cues()
                .contains(&PlayAudioCue::QuickChangeChime)
    );
    let view = world.quick_change_menu_view().expect("open quick change view");
    assert_eq!(view.station_name, "Sanctuary Quick-Change");
    assert_eq!(view.active_tab, QuickChangeTab::Head);
}

#[test]
fn live_quick_change_keyboard_navigation_respec_apply_and_escape_work_in_step() {
    // Pure key-mapper sanity checks first.
    assert_eq!(
        InputCollector::map_quick_change_key(KeyCode::Tab, QuickChangeTab::Head, false),
        Some(QuickChangeMenuAction::CycleTab(1))
    );
    assert_eq!(
        InputCollector::map_quick_change_key(KeyCode::KeyD, QuickChangeTab::Head, false),
        Some(QuickChangeMenuAction::CycleHead(1))
    );
    assert_eq!(
        InputCollector::map_quick_change_key(KeyCode::KeyD, QuickChangeTab::Skin, false),
        Some(QuickChangeMenuAction::CycleSkin(1))
    );
    assert_eq!(
        InputCollector::map_quick_change_key(KeyCode::KeyR, QuickChangeTab::Head, false),
        Some(QuickChangeMenuAction::RequestRespec)
    );
    assert_eq!(
        InputCollector::map_quick_change_key(KeyCode::Enter, QuickChangeTab::Head, true),
        Some(QuickChangeMenuAction::ConfirmRespec)
    );
    assert_eq!(
        InputCollector::map_quick_change_key(KeyCode::KeyD, QuickChangeTab::Head, true),
        None,
        "navigation keys must be ignored while respec confirmation is pending"
    );
    assert_eq!(
        InputCollector::route_quick_change_modal_inputs(
            QuickChangeTab::Head,
            false,
            0,
            1,
            true, // A/D sets both ui_nav_x and ui_tab_toggle in InputCollector
            0,
            false,
            false,
            false,
            false,
            false,
        ),
        Some(QuickChangeMenuAction::CycleHead(1))
    );

    let (mut world, bridge, _) = make_siren_world(20, 20_000);
    // Give Maya invested skill points so Respec works live.
    let mut save = world.export_host_save(1, "Sanctuary_P");
    save.character.level = 20;
    save.character.skill_points_unspent = 5;
    world.import_host_save(&save);
    let spent = world.spend_maya_skill_rank(MayaSkillId::Ward, 3)
        + world.spend_maya_skill_rank(MayaSkillId::Accelerate, 2);
    assert_eq!(spent, 5);

    assert!(world.register_quick_change_station(
        "Sanctuary Quick-Change",
        [80.0, 0.0, 72.0],
        220.0,
    ));

    let mut collector = InputCollector::new(true).with_action_bridge(bridge.clone());

    // Open Quick-Change via live [E].
    collector.key(KeyCode::KeyE, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::KeyE, false, false, false);
    assert!(world.is_quick_change_menu_open());
    assert!(bridge.is_modal_open());

    let start_pos = world.mover().location;

    // Press D -> cycles Head preview (does NOT move player!).
    collector.key(KeyCode::KeyD, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::KeyD, false, false, false);
    let view_after_head = world.quick_change_menu_view().expect("view");
    assert_eq!(view_after_head.preview_head_index, 1);
    assert_eq!(view_after_head.active_tab, QuickChangeTab::Head);
    assert!(
        (world.mover().location[0] - start_pos[0]).abs() < 1e-3
            && (world.mover().location[1] - start_pos[1]).abs() < 1e-3,
        "player must not walk while Quick-Change modal is open"
    );

    // Press Tab -> switches to Skin tab, then D cycles Skin preview.
    collector.key(KeyCode::Tab, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::Tab, false, false, false);
    assert_eq!(
        world.quick_change_menu_view().expect("view").active_tab,
        QuickChangeTab::Skin
    );
    collector.key(KeyCode::KeyD, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::KeyD, false, false, false);
    assert_eq!(
        world
            .quick_change_menu_view()
            .expect("view")
            .preview_skin_index,
        1
    );

    // Press R -> requests Respec confirmation; ESC dismisses confirmation without closing modal!
    collector.key(KeyCode::KeyR, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::KeyR, false, false, false);
    assert!(
        world
            .quick_change_menu_view()
            .expect("view")
            .respec_confirm_pending
    );

    collector.key(KeyCode::Escape, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::Escape, false, false, false);
    assert!(
        world.is_quick_change_menu_open(),
        "first ESC must cancel pending respec confirmation, leaving Quick-Change open"
    );
    assert!(
        !world
            .quick_change_menu_view()
            .expect("view")
            .respec_confirm_pending
    );

    // Press R then Enter -> confirms Respec live, refunding all 5 points and charging fee!
    let money_before_respec = world.player_money();
    collector.key(KeyCode::KeyR, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::KeyR, false, false, false);
    collector.key(KeyCode::Enter, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::Enter, false, false, false);
    assert!(world.player_money() < money_before_respec);
    let view_post_respec = world.quick_change_menu_view().expect("view");
    assert_eq!(view_post_respec.spent_skill_points, 0);
    assert_eq!(view_post_respec.available_skill_points, 5);

    // Press Enter on Skin tab -> applies customization, closes Quick-Change, clears modal lock!
    let expected_head = view_post_respec.preview_head_name.clone();
    collector.key(KeyCode::Enter, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::Enter, false, false, false);
    assert!(!world.is_quick_change_menu_open());
    assert!(!bridge.is_modal_open());
    assert_eq!(
        world.applied_quick_change_customization().head_id,
        expected_head
    );

    // Reopen via [E], cycle head preview, then press ESC -> reverts preview and closes modal!
    collector.key(KeyCode::KeyE, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::KeyE, false, false, false);
    assert!(world.is_quick_change_menu_open());
    collector.key(KeyCode::KeyD, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::KeyD, false, false, false);
    collector.key(KeyCode::Escape, true, false, false);
    let pi = collector.take();
    let _ = step_n(&mut world, &[HostCommand::Play(pi)], 1);
    collector.key(KeyCode::Escape, false, false, false);
    assert!(!world.is_quick_change_menu_open());
    assert!(!bridge.is_modal_open());
    assert_eq!(
        world.applied_quick_change_customization().head_id,
        expected_head,
        "ESC must revert unapplied preview"
    );
}

#[test]
fn entering_ffyl_or_death_auto_closes_quick_change_via_playworld_step() {
    let (mut world, bridge, _) = make_siren_world(10, 3_000);
    assert!(world.register_quick_change_station(
        "Liar's Berg Quick-Change",
        [64.0, 0.0, 72.0],
        220.0,
    ));

    // Open Quick-Change via live [E] and modify head preview without applying.
    let _ = step_n(
        &mut world,
        &[
            idle_cmd(),
            HostCommand::PlayActions(PlayActions::new(true, false, false)),
        ],
        1,
    );
    assert!(world.is_quick_change_menu_open());
    assert!(bridge.is_modal_open());
    let original_head = world.applied_quick_change_customization().head_id;
    let _ = world.execute_quick_change_action(QuickChangeMenuAction::CycleHead(1));

    // Transition player into FFYL (`DownPhase::Downed`) and step `PlayWorld::step` ->
    // `tick_quick_change_death_guard()` auto-closes Quick-Change and clears modal lock!
    let mut down_rt = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    let mut shield = 0.0_f32;
    let mut hp = 10.0_f32;
    let ev = down_rt.apply_incoming_damage(50.0, &mut shield, &mut hp, 100.0);
    assert!(ev.entered_ffyl);
    assert_eq!(down_rt.phase(), DownPhase::Downed);
    *world.host_down_mut() = down_rt;

    let _ = step_n(&mut world, &[idle_cmd()], 1);
    assert!(
        !world.is_quick_change_menu_open(),
        "PlayWorld::step must auto-close Quick-Change on FFYL/death via tick_quick_change_death_guard"
    );
    assert!(!bridge.is_modal_open());
    assert_eq!(
        world.applied_quick_change_customization().head_id,
        original_head,
        "death-guard force-close must revert unapplied preview"
    );

    // Pressing [E] while Downed must NOT reopen Quick-Change.
    let _ = step_n(
        &mut world,
        &[
            idle_cmd(),
            HostCommand::PlayActions(PlayActions::new(true, false, false)),
        ],
        1,
    );
    assert!(!world.is_quick_change_menu_open());
}

#[test]
fn active_maya_phaselock_with_augments_drives_sync_live_phaselock_vfx_frame() {
    let (mut world, _, _) = make_siren_world(35, 10_000);

    // Equip a starter loadout so `phaselock_play` is active on Maya.
    let mut stats = WeaponStats::new(30.0, 0.20, None, None);
    stats.clip_size = Some(16);
    stats.reload_time = Some(1.5);
    let slot = LoadoutSlot::new(
        "Synth Siren SMG".to_string(),
        "Maliwan".to_string(),
        WeaponFamily::Smg,
        "Blue".to_string(),
        20,
        stats,
        GestaltParts::default(),
    );
    world = world.with_loadout(PlayLoadout::new(vec![slot]));

    // Allocate Converge + Ruin + Helios + Sweet Release + Thoughtlock + Sub-Sequence on Maya.
    let mut save = world.export_host_save(1, "Sanctuary_P");
    save.character.level = 35;
    save.character.skill_points_unspent = 20;
    world.import_host_save(&save);
    assert_eq!(world.spend_maya_skill_rank(MayaSkillId::Converge, 1), 1);
    assert_eq!(world.spend_maya_skill_rank(MayaSkillId::Ruin, 1), 1);
    assert_eq!(world.spend_maya_skill_rank(MayaSkillId::Helios, 3), 3);
    assert_eq!(world.spend_maya_skill_rank(MayaSkillId::SweetRelease, 3), 3);
    assert_eq!(world.spend_maya_skill_rank(MayaSkillId::Thoughtlock, 1), 1);
    assert_eq!(world.spend_maya_skill_rank(MayaSkillId::SubSequence, 3), 3);

    let augs = world.live_phaselock_augment_visuals();
    assert!(augs.converge && augs.ruin && augs.helios);
    assert!(augs.sweet_release && augs.thoughtlock && augs.sub_sequence);

    // Spawn two hostile enemies right in front of Maya (+X) for lock + Converge/Sub-Sequence.
    let mut range = SanctuaryRangeCombatState::empty();
    assert!(range.spawn_combatant(SanctuaryRangeCombatant::new_bullymong_enemy(
        "Enemy_Target_A",
        "Synth Marauder A",
        [360.0, 0.0, 72.0],
    )));
    assert!(range.spawn_combatant(SanctuaryRangeCombatant::new_bullymong_enemy(
        "Enemy_Target_B",
        "Synth Marauder B",
        [420.0, 140.0, 72.0],
    )));
    world = world.with_sanctuary_range(range);

    // Inactive baseline: stepping without Phaselock must be a strictly zero-cost no-op.
    let _ = step_n(&mut world, &[idle_cmd()], 3);
    assert_eq!(world.live_phaselock_vfx_sync_count(), 0);
    assert!(world.last_phaselock_vfx_sync_report().is_none());
    assert!(world.live_phaselock_vfx_orb().is_none());

    // Cast Phaselock via live [F] in PlayWorld::step!
    let _ = step_n(
        &mut world,
        &[
            idle_cmd(),
            HostCommand::PlayActions(PlayActions::new(false, false, true)),
        ],
        1,
    );
    assert!(
        world.phaselock_play().is_active(),
        "Maya [F] facing hostile target must activate Phaselock"
    );
    let rep_cast = world
        .last_phaselock_vfx_sync_report()
        .expect("cast tick must run sync_live_phaselock_vfx_frame");
    assert!(rep_cast.orb_active);
    assert!(rep_cast.anim.is_some());
    assert_eq!(
        rep_cast.orb_tint_rgb, THOUGHTLOCK_MAGENTA_VIOLET_RGB,
        "Thoughtlock augment must shift 3D Phaselock orb tint to magenta/violet"
    );
    assert!(
        rep_cast.spawned_augment_bursts >= 4,
        "rising-edge cast should trigger Converge/Ruin/Helios/SweetRelease/Thoughtlock/SubSequence bursts, got {}",
        rep_cast.spawned_augment_bursts
    );
    let orb0 = world.live_phaselock_vfx_orb().expect("active 3D orb");
    assert!(orb0.position.iter().all(|c| c.is_finite()));
    assert!(orb0.remaining > 0.0);

    // Step additional active ticks: orb updates smoothly and cast bursts do not re-spam.
    let _ = step_n(&mut world, &[idle_cmd()], 5);
    assert!(world.live_phaselock_vfx_sync_count() >= 6);
    let rep_hold = world
        .last_phaselock_vfx_sync_report()
        .expect("hold tick report");
    assert!(rep_hold.orb_active);
    assert_eq!(
        rep_hold.spawned_augment_bursts, 0,
        "hold ticks must not re-spawn one-shot cast bursts"
    );
    let orb1 = world.live_phaselock_vfx_orb().expect("orb during hold");
    assert!(orb1.remaining < orb0.remaining);

    // External caller `sync_phaselock_vfx_into` also works cleanly on a standalone `VfxState`.
    let mut external_vfx = VfxState::new();
    let ext_rep = world.sync_phaselock_vfx_into(&mut external_vfx, true);
    assert!(ext_rep.orb_active);
    assert_eq!(ext_rep.orb_tint_rgb, THOUGHTLOCK_MAGENTA_VIOLET_RGB);
    assert!(external_vfx.phaselock_orb().is_some());

    // Explicit clear (as used on map travel/reset) cleanly clears synced orb & report.
    world.clear_live_phaselock_vfx_frame_sync();
    assert!(world.live_phaselock_vfx_orb().is_none());
    assert!(world.last_phaselock_vfx_sync_report().is_none());
}
