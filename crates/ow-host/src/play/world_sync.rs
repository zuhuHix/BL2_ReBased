//! Owner: lane H-PLAY-SYNC. Wave-2 `PlayWorld` gameplay synchronization pipeline (`ParityMode::Off` only):
//! bridges H4 `Mover` <-> `ow_world::World` Maya player pawn, `HostAiRuntime`, `Gun::step_combat` +
//! `dispatch_combat_shot`, `HostInteract`, `DownController`, dynamic `WorldPawnSnapshot` + loot markers,
//! and headless `RuffleMoviePlayer` stepping behind a strictly `Send` request/reply channel (`GameplayWorldLink`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Host integration over the Wave-1 modules (`ai`, `weapon`,
//! `interact`, `down`, `anim`, `ui`, `world`).
//!
//! **UNVERIFIED status:** Every host-sync rule here (H4 `Mover` -> world pawn pose push, authoritative
//! displacement threshold, default enemy cylinder fallback, interact priority order, HUD variable mapping,
//! and headless movie stepping) is a labelled host stand-in and remains **UNVERIFIED** in the running game.
//!
//! **`ParityMode::Reference` invariance:** `GameplayWorld::new` and `GameplayWorld::step_gameplay` refuse
//! `ParityMode::Reference` write-free and load-free with `NotYet::not_read`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;

use ow_assets::movement::level::LevelCollision;
use ow_core::units::Rotator;
use ow_core::{DetSet, NotYet, ObjectPath, ParityMode};
use ow_mission::interactive::UT_PRIMARY;
use ow_mission::slice::FireMissionSlice;
use ow_mission::tracker::Status as MissionStatus;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_ui::movie::{MovieDescriptor, MovieError, MovieHandle};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::{World, WorldError};

use crate::ai::{AiHostError, AiPawnRegistration, HostAiRuntime};
use crate::anim::arms::ArmsAction;
use crate::anim::pawns::{PawnPoseState, PawnRole, WorldPawnSnapshot};
use crate::down::{
    DownConfig, DownConstraints, DownController, DownHostError, DownPhase, HostDownState, RespawnHandoff,
};
use crate::frame::normalize_axis;
use crate::interact::{
    AimPose, FireMissionAction, HostInteract, InteractiveTarget, PhaselockCandidate, PhaselockCastOutcome,
    PhaselockCastRequest, PickupTakeOutcome, WILLOW_PICKUP_CLASS,
};
use crate::movement::collide::{CollisionWorld, Shape};
use crate::movement::geom::{V3, is_finite};
use crate::nav::NavMap;
use crate::play::ui_layer::{HeadlessUiHost, install_headless_movie_service};
use crate::sim::{GameplayStop, HudSnapshot, PhaselockHudState, UiSnapshot};
use crate::weapon::{
    CombatHitContext, Gun, PawnShotHit, PawnTarget, Shot, ShotHit, TraceTarget, dispatch_combat_shot,
    dispatch_pawn_hit, resolve_equipped_weapon,
};
use crate::world::{
    ActiveMissionSnapshot, BehaviorDispatchEffect, Halt, LevelCollisionProvider, LoadSummary,
    LoadedLevelPackages, MatineeBindings, MissionBridgeEvent, MissionDiscoveryReport,
    ObjectiveProgressSnapshot, PAWN_CLASS, PawnActor, WorldFrame, WorldMissionBridge, build_installed,
    install_level_collision_provider, install_world_mission_bridge, read_player,
    run_physics_step_with_matinee, world_mission_bridge,
};

/// Record cited by `NotYet` refusals emitted by this module.
pub const RECORD: &str = "docs/rust-port/SLICE_RUN_PLAN.md; lane H-PLAY-SYNC";

/// Upper bound on queued [`GameplayStepCmd`] commands buffered between ticks (`UNVERIFIED` cap).
pub const MAX_PENDING_STEP_COMMANDS: usize = 256;

/// Minimum position difference (uu) between the pushed H4 mover location and post-tick world pawn `Location`
/// treated as an authoritative world teleport/displacement (host stand-in, UNVERIFIED in game).
pub const AUTHORITATIVE_TELEPORT_EPSILON: f32 = 0.5;

/// Host stand-in fallback collision cylinder for enemy pawns that declare no `CylinderComponent` (UNVERIFIED).
pub const FALLBACK_ENEMY_SHAPE: Shape = Shape::Cylinder {
    radius: 42.0,
    half_height: 82.0,
};

/// Sentinel `ShotHit::brush` value when the primary combat pellet struck a world pawn rather than a map brush.
pub const PAWN_HIT_BRUSH_SENTINEL: u32 = u32::MAX;

/// Default bounded detach record capacity for [`ow_world::actors::NetworkPcDestroyDetach`] installed by
/// [`install_first_hour_off_mode_services`] (`ParityMode::Off` only; **UNVERIFIED**).
pub const DEFAULT_NETWORK_PC_DETACH_RECORDS: usize = 64;

/// Default bounded record capacity for [`ow_vm::interp::UnboundDelegateNoOp`] installed by
/// [`install_first_hour_off_mode_services`] (`ParityMode::Off` only; **UNVERIFIED**).
pub const DEFAULT_UNBOUND_DELEGATE_RECORDS: usize = 64;

/// Default bounded record capacity for [`ow_world::world::component_setters::DeferredReattachQueue`]
/// installed by [`install_first_hour_off_mode_services`] (`ParityMode::Off` only; **UNVERIFIED**).
pub const DEFAULT_DEFERRED_REATTACH_RECORDS: usize = 64;

/// Default bounded record capacity for [`ow_world::world::collision_setters::CollisionFilterUpdateQueue`]
/// installed by [`install_first_hour_off_mode_services`] (`ParityMode::Off` only; **UNVERIFIED**).
pub const DEFAULT_COLLISION_FILTER_RECORDS: usize = 64;

/// Default bounded record capacity for [`ow_world::world::proxy_natives::CollisionSizeTouchStub`]
/// installed by [`install_first_hour_off_mode_services`] (`ParityMode::Off` only; **UNVERIFIED**).
pub const DEFAULT_COLLISION_SIZE_TOUCH_RECORDS: usize = 64;

/// Default initial Golden Key balance seeded into [`ow_vm::api::GoldenKeyBalance`] during
/// [`GameplayWorld::new`] (`ParityMode::Off` only; **UNVERIFIED**).
pub const DEFAULT_INITIAL_GOLDEN_KEYS: u32 = 1;

/// Per-tick bounded telemetry drained from the `#1485` opt-in `ParityMode::Off` VM/world services
/// (`UnboundDelegateNoOp`, `DeferredReattachQueue`, `CollisionFilterUpdateQueue`,
/// `CollisionSizeTouchStub`, `RenderHookNoOpState`; **UNVERIFIED** in the running game).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OffServiceDrainTelemetry {
    /// Unbound or pending-kill delegate calls drained from `UnboundDelegateNoOp` during this tick.
    pub unbound_delegate_drained: u64,
    /// Cumulative records dropped by `UnboundDelegateNoOp` when its bounded ring reached capacity.
    pub unbound_delegate_dropped: u64,
    /// Cumulative unbound delegate calls observed by `UnboundDelegateNoOp`.
    pub unbound_delegate_unbound_total: u64,
    /// Cumulative pending-kill delegate calls observed by `UnboundDelegateNoOp`.
    pub unbound_delegate_pending_kill_total: u64,
    /// Deferred component reattach records drained from `DeferredReattachQueue` during this tick.
    pub deferred_reattach_drained: u64,
    /// Cumulative records dropped by `DeferredReattachQueue` when its bounded ring reached capacity.
    pub deferred_reattach_dropped: u64,
    /// Rigid-body / actor-collision filter records drained from `CollisionFilterUpdateQueue` during this tick.
    pub collision_filter_drained: u64,
    /// Cumulative records dropped by `CollisionFilterUpdateQueue` when its bounded ring reached capacity.
    pub collision_filter_dropped: u64,
    /// Geometry-bearing `SetCollisionSize` touch stub records drained from `CollisionSizeTouchStub` during this tick.
    pub collision_size_touch_drained: u64,
    /// Cumulative records dropped by `CollisionSizeTouchStub` when its bounded ring reached capacity.
    pub collision_size_touch_dropped: u64,
    /// `true` when `RenderHookNoOpState` is installed on the VM (`ParityMode::Off`).
    pub render_hook_noop_installed: bool,
}

/// Summary returned by [`install_first_hour_off_mode_services`] reporting which opt-in
/// `ParityMode::Off` core VM services were newly installed, already present, or failed to install
/// (**UNVERIFIED** in the running game).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirstHourOffServiceReport {
    /// Count of opt-in `ParityMode::Off` services newly installed during this call
    /// (always `0` when `vm.parity != ParityMode::Off` or on an idempotent repeat call).
    pub installed_count: usize,
    /// Count of opt-in `ParityMode::Off` services already present on `vm` before this call.
    pub already_installed_count: usize,
    /// Total number of opt-in `ParityMode::Off` services covered by the installer when `vm.parity == ParityMode::Off`.
    pub total_services: usize,
    /// Names of services newly installed during this call.
    pub installed: Vec<&'static str>,
    /// Names of services skipped because they were already present.
    pub already_installed: Vec<&'static str>,
    /// Non-fatal `(service_name, error_message)` entries for any service that failed to register.
    pub errors: Vec<(&'static str, String)>,
}

fn clamp_golden_keys_i32(keys: u32) -> i32 {
    i32::try_from(keys).unwrap_or(i32::MAX)
}

/// Deterministic `ParityMode::Off` fallback roll for `ShieldPenetrationRollHookOff` when
/// `0.001 < chance < 100.0` (**UNVERIFIED** in the running game; zero-panic, non-finite-safe).
fn off_shield_penetration_roll_fallback(
    _source: Option<ow_object::ids::ClassId>,
    _instigator: Option<ObjRef>,
    chance: f32,
) -> Result<bool, VmError> {
    Ok(chance.is_finite() && chance >= 50.0)
}

/// Headless `ParityMode::Off` no-op receiver for `OffShieldSkillEventHook` during `OnShieldDepleted`
/// (**UNVERIFIED** in the running game).
fn off_shield_skill_event_noop(
    _entry: ObjRef,
    _skill_def: ObjRef,
    _damage_type: u8,
    _notified_after_full: bool,
) -> Result<(), VmError> {
    Ok(())
}

fn install_off_service<T: 'static>(
    vm: &mut Vm,
    report: &mut FirstHourOffServiceReport,
    name: &'static str,
    installer: impl FnOnce(&mut Vm) -> Result<(), VmError>,
) {
    report.total_services += 1;
    if vm.service::<T>().is_some() {
        report.already_installed_count += 1;
        report.already_installed.push(name);
        return;
    }
    match installer(vm) {
        Ok(()) => {
            report.installed_count += 1;
            report.installed.push(name);
        }
        Err(e) => report.errors.push((name, e.to_string())),
    }
}

fn install_toggleable_off_service<T: 'static>(
    vm: &mut Vm,
    report: &mut FirstHourOffServiceReport,
    name: &'static str,
    is_enabled: impl FnOnce(&T) -> bool,
    installer: impl FnOnce(&mut Vm) -> Result<bool, VmError>,
) {
    report.total_services += 1;
    let already = vm
        .service::<T>()
        .is_some_and(|cell| cell.try_borrow().is_ok_and(|g| is_enabled(&g)));
    if already {
        report.already_installed_count += 1;
        report.already_installed.push(name);
        return;
    }
    match installer(vm) {
        Ok(true) => {
            report.installed_count += 1;
            report.installed.push(name);
        }
        Ok(false) => {
            report.already_installed_count += 1;
            report.already_installed.push(name);
        }
        Err(e) => report.errors.push((name, e.to_string())),
    }
}

/// Idempotently installs all available opt-in `ParityMode::Off` First-Hour core fallback services
/// across `ow-vm`, `ow-world`, `ow-combat`, `ow-inventory`, `ow-mission`, `ow-behavior`, and
/// `ow-skills` (**UNVERIFIED** in the running game).
///
/// **`ParityMode::Reference` invariance:** returns immediately with `installed_count == 0` and
/// zero writes or log mutations whenever `vm.parity != ParityMode::Off`.
///
/// **Idempotency:** repeat calls skip already-installed services without panicking or erroring.
pub fn install_first_hour_off_mode_services(
    vm: &mut Vm,
    initial_golden_keys: u32,
) -> FirstHourOffServiceReport {
    let mut report = FirstHourOffServiceReport::default();
    if vm.parity != ParityMode::Off {
        return report;
    }

    // ow-vm (#1457 + #1485) — Golden Keys, outerless Object.PathName, read-only QueryInterface fallback,
    // and bounded UnboundDelegateNoOp (UNVERIFIED).
    let keys_i32 = clamp_golden_keys_i32(initial_golden_keys);
    install_off_service::<ow_vm::api::GoldenKeyBalance>(
        vm,
        &mut report,
        "ow_vm::GoldenKeyBalance",
        |v| ow_vm::api::enable_golden_key_balance(v, keys_i32).map(|_| ()),
    );
    install_off_service::<ow_vm::path_name::UnouteredPathNameFallback>(
        vm,
        &mut report,
        "ow_vm::UnouteredPathNameFallback",
        ow_vm::path_name::enable_unoutered_path_name_fallback,
    );
    install_off_service::<ow_vm::api::ReadOnlyInterfaceFallback>(
        vm,
        &mut report,
        "ow_vm::ReadOnlyInterfaceFallback",
        ow_vm::api::enable_read_only_interface_fallback,
    );
    install_off_service::<ow_vm::interp::UnboundDelegateNoOp>(
        vm,
        &mut report,
        "ow_vm::UnboundDelegateNoOp",
        |v| ow_vm::interp::enable_unbound_delegate_noop(v, DEFAULT_UNBOUND_DELEGATE_RECORDS).map(|_| ()),
    );

    // ow-world (#1457 + Hub Ruling R1 + #1485) — network PC destroy detach, headless destroy presentation,
    // deferred reattach queue, collision filter update queue, geometry-bearing SetCollisionSize touch stub,
    // and read-only body-composition render hook no-op state (UNVERIFIED).
    install_off_service::<ow_world::actors::NetworkPcDestroyDetach>(
        vm,
        &mut report,
        "ow_world::NetworkPcDestroyDetach",
        |v| ow_world::actors::enable_network_pc_destroy_detach(v, DEFAULT_NETWORK_PC_DETACH_RECORDS).map(|_| ()),
    );
    install_off_service::<ow_world::actors::HeadlessDestroyPresentation>(
        vm,
        &mut report,
        "ow_world::HeadlessDestroyPresentation",
        ow_world::actors::enable_headless_destroy_presentation,
    );
    install_off_service::<ow_world::world::component_setters::DeferredReattachQueue>(
        vm,
        &mut report,
        "ow_world::DeferredReattachQueue",
        |v| {
            ow_world::world::component_setters::enable_deferred_reattach_queue(
                v,
                DEFAULT_DEFERRED_REATTACH_RECORDS,
            )
            .map(|_| ())
        },
    );
    install_off_service::<ow_world::world::collision_setters::CollisionFilterUpdateQueue>(
        vm,
        &mut report,
        "ow_world::CollisionFilterUpdateQueue",
        |v| {
            ow_world::world::collision_setters::enable_collision_filter_update_queue(
                v,
                DEFAULT_COLLISION_FILTER_RECORDS,
            )
            .map(|_| ())
        },
    );
    install_off_service::<ow_world::world::proxy_natives::CollisionSizeTouchStub>(
        vm,
        &mut report,
        "ow_world::CollisionSizeTouchStub",
        |v| {
            ow_world::world::proxy_natives::enable_collision_size_touch_stub(
                v,
                DEFAULT_COLLISION_SIZE_TOUCH_RECORDS,
            )
            .map(|_| ())
        },
    );
    install_off_service::<ow_world::world::render_hooks::RenderHookNoOpState>(
        vm,
        &mut report,
        "ow_world::RenderHookNoOpState",
        ow_world::world::render_hooks::enable_render_hook_noop_state,
    );

    // ow-combat (#1467 + headless presentation stand-ins) — shield depletion, Phaselock socket fallback,
    // injured overlay duration midpoint, XP player-count clamp, and headless combat presentation (UNVERIFIED).
    install_off_service::<ow_combat::shield_depleted::HeadlessLostShieldAnim>(
        vm,
        &mut report,
        "ow_combat::HeadlessLostShieldAnim",
        ow_combat::shield_depleted::enable_headless_lost_shield_anim,
    );
    install_off_service::<ow_combat::shield_depleted::ShieldPenetrationRollHookOff>(
        vm,
        &mut report,
        "ow_combat::ShieldPenetrationRollHookOff",
        |v| {
            ow_combat::shield_depleted::install_shield_penetration_roll_hook_off(
                v,
                off_shield_penetration_roll_fallback,
            )
        },
    );
    install_off_service::<ow_combat::shield_depleted::OffShieldSkillEventHook>(
        vm,
        &mut report,
        "ow_combat::OffShieldSkillEventHook",
        |v| {
            ow_combat::shield_depleted::install_off_shield_skill_event_hook(
                v,
                off_shield_skill_event_noop,
            )
        },
    );
    install_off_service::<ow_combat::phaselock_target::HeadlessSocketTargetFallback>(
        vm,
        &mut report,
        "ow_combat::HeadlessSocketTargetFallback",
        ow_combat::phaselock_target::enable_headless_socket_target_fallback,
    );
    install_off_service::<ow_combat::l13_injured_tail::HeadlessOverlayDurationFallback>(
        vm,
        &mut report,
        "ow_combat::HeadlessOverlayDurationFallback",
        ow_combat::l13_injured_tail::enable_headless_overlay_duration_fallback,
    );
    install_off_service::<ow_combat::xp::HeadlessXpPlayerCountClamp>(
        vm,
        &mut report,
        "ow_combat::HeadlessXpPlayerCountClamp",
        ow_combat::xp::enable_headless_xp_player_count_clamp,
    );
    install_off_service::<ow_combat::bleed_natives::HeadlessDyingScream>(
        vm,
        &mut report,
        "ow_combat::HeadlessDyingScream",
        ow_combat::bleed_natives::enable_headless_dying_scream,
    );
    install_off_service::<ow_combat::dialog_templates::HeadlessTemplateDialogChatter>(
        vm,
        &mut report,
        "ow_combat::HeadlessTemplateDialogChatter",
        ow_combat::dialog_templates::enable_headless_template_dialog_chatter,
    );
    install_off_service::<ow_combat::recent_damage::HeadlessRecentDamageHudNoOp>(
        vm,
        &mut report,
        "ow_combat::HeadlessRecentDamageHudNoOp",
        ow_combat::recent_damage::enable_headless_recent_damage_hud_no_op,
    );
    install_off_service::<ow_combat::second_wind::HeadlessSecondWindPresentationNoOp>(
        vm,
        &mut report,
        "ow_combat::HeadlessSecondWindPresentationNoOp",
        ow_combat::second_wind::enable_headless_second_wind_presentation_no_op,
    );
    install_off_service::<ow_combat::status_effects::HeadlessStatusEffectPresentation>(
        vm,
        &mut report,
        "ow_combat::HeadlessStatusEffectPresentation",
        ow_combat::status_effects::enable_headless_status_effect_presentation,
    );
    install_off_service::<ow_combat::l5_pickup_spawn::HeadlessWeaponPresentationNoOp>(
        vm,
        &mut report,
        "ow_combat::HeadlessWeaponPresentationNoOp",
        ow_combat::l5_pickup_spawn::enable_headless_weapon_presentation_no_op,
    );

    // ow-inventory (#1468 + First-Hour policies) — pickup, HUD harness, attach-mesh, equip, globals,
    // anim-tree, and gestalt Off fallback policies (UNVERIFIED).
    install_off_service::<ow_inventory::pickup::PickupFallbackPolicy>(
        vm,
        &mut report,
        "ow_inventory::PickupFallbackPolicy",
        ow_inventory::pickup::enable_pickup_fallback,
    );
    install_off_service::<ow_inventory::hud_harness::HudHarnessFallbackPolicy>(
        vm,
        &mut report,
        "ow_inventory::HudHarnessFallbackPolicy",
        ow_inventory::hud_harness::enable_hud_harness_fallback,
    );
    install_off_service::<ow_inventory::attach_mesh::AttachMeshFallbackPolicy>(
        vm,
        &mut report,
        "ow_inventory::AttachMeshFallbackPolicy",
        ow_inventory::attach_mesh::enable_attach_mesh_fallback,
    );
    install_off_service::<ow_inventory::equip::EquipFallbackPolicy>(
        vm,
        &mut report,
        "ow_inventory::EquipFallbackPolicy",
        ow_inventory::equip::enable_equip_fallback,
    );
    install_off_service::<ow_inventory::globals::GlobalsFallbackPolicy>(
        vm,
        &mut report,
        "ow_inventory::GlobalsFallbackPolicy",
        ow_inventory::globals::enable_globals_fallback,
    );
    install_off_service::<ow_inventory::anim_tree::AnimTreeFallbackPolicy>(
        vm,
        &mut report,
        "ow_inventory::AnimTreeFallbackPolicy",
        ow_inventory::anim_tree::enable_anim_tree_fallback,
    );
    install_off_service::<ow_inventory::gestalt::GestaltFallbackPolicy>(
        vm,
        &mut report,
        "ow_inventory::GestaltFallbackPolicy",
        ow_inventory::gestalt::enable_gestalt_fallback,
    );

    // ow-mission (#1469 + bounded balance refresh) — optional rewards, behavior, mission list, balance refresh,
    // dialog ancestor match, interactive usability, dummy damage, unknown objective set, kill credit (UNVERIFIED).
    install_off_service::<ow_mission::bridge::OptionalRewardsFallbackOff>(
        vm,
        &mut report,
        "ow_mission::OptionalRewardsFallbackOff",
        ow_mission::bridge::enable_optional_rewards_fallback_off,
    );
    install_off_service::<ow_mission::bridge::BehaviorFallbackOff>(
        vm,
        &mut report,
        "ow_mission::BehaviorFallbackOff",
        ow_mission::bridge::enable_behavior_fallback_off,
    );
    install_off_service::<ow_mission::bridge::MissionListFallbackOff>(
        vm,
        &mut report,
        "ow_mission::MissionListFallbackOff",
        ow_mission::bridge::enable_mission_list_fallback_off,
    );
    install_off_service::<ow_mission::bridge::BoundedBalanceRefreshOff>(
        vm,
        &mut report,
        "ow_mission::BoundedBalanceRefreshOff",
        ow_mission::bridge::enable_bounded_balance_refresh_off,
    );
    install_off_service::<ow_mission::dialog::DialogAncestorMatchOff>(
        vm,
        &mut report,
        "ow_mission::DialogAncestorMatchOff",
        ow_mission::dialog::enable_dialog_ancestor_match_off,
    );
    install_off_service::<ow_mission::interactive::InteractiveFallbackOff>(
        vm,
        &mut report,
        "ow_mission::InteractiveFallbackOff",
        ow_mission::interactive::enable_interactive_fallback_off,
    );
    install_off_service::<ow_mission::slice::DummyDamageFallbackOff>(
        vm,
        &mut report,
        "ow_mission::DummyDamageFallbackOff",
        ow_mission::slice::enable_dummy_damage_fallback_off,
    );
    install_off_service::<ow_mission::tracker::UnknownObjectiveSetFallbackOff>(
        vm,
        &mut report,
        "ow_mission::UnknownObjectiveSetFallbackOff",
        ow_mission::tracker::enable_unknown_objective_set_fallback_off,
    );
    install_off_service::<ow_mission::tracker::kill_credit::KillCreditFallbackOff>(
        vm,
        &mut report,
        "ow_mission::KillCreditFallbackOff",
        ow_mission::tracker::kill_credit::enable_kill_credit_fallback_off,
    );

    // ow-behavior & ow-skills (#1450) — unregistered behavior boundary, scalar payload skip, player skill proxies (UNVERIFIED).
    install_toggleable_off_service::<ow_behavior::registry::UnregisteredBehaviorFallbackOff>(
        vm,
        &mut report,
        "ow_behavior::UnregisteredBehaviorFallbackOff",
        ow_behavior::registry::UnregisteredBehaviorFallbackOff::is_enabled,
        ow_behavior::registry::enable_unregistered_fallback_off,
    );
    install_toggleable_off_service::<ow_behavior::kernel::ScalarPayloadFallbackOff>(
        vm,
        &mut report,
        "ow_behavior::ScalarPayloadFallbackOff",
        ow_behavior::kernel::ScalarPayloadFallbackOff::is_enabled,
        ow_behavior::kernel::enable_scalar_payload_fallback_off,
    );
    install_toggleable_off_service::<ow_skills::tree::PlayerSkillProxyTable>(
        vm,
        &mut report,
        "ow_skills::PlayerSkillProxyTable",
        ow_skills::tree::PlayerSkillProxyTable::is_enabled,
        ow_skills::tree::enable_player_skill_proxy_off,
    );

    report
}

/// Synchronizes a live Golden Key count into the VM's [`ow_vm::api::GoldenKeyBalance`] service when
/// running in `ParityMode::Off` and the service is installed (**UNVERIFIED** in the running game).
///
/// Returns `true` when the balance was updated cleanly, or `false` in `ParityMode::Reference`, when
/// `GoldenKeyBalance` is absent, or if the service is currently borrowed (never panics).
pub fn sync_golden_key_balance(vm: &Vm, count: u32) -> bool {
    if vm.parity != ParityMode::Off {
        return false;
    }
    let Some(service) = vm.service::<ow_vm::api::GoldenKeyBalance>() else {
        return false;
    };
    let Ok(mut balance) = service.try_borrow_mut() else {
        return false;
    };
    balance.set(clamp_golden_keys_i32(count));
    true
}

/// Reads the current Golden Key count from the VM's [`ow_vm::api::GoldenKeyBalance`] service in
/// `ParityMode::Off` (**UNVERIFIED** in the running game). Returns `None` in `ParityMode::Reference`,
/// when absent, or if currently borrowed.
pub fn read_golden_key_balance(vm: &Vm) -> Option<u32> {
    if vm.parity != ParityMode::Off {
        return None;
    }
    let service = vm.service::<ow_vm::api::GoldenKeyBalance>()?;
    let balance = service.try_borrow().ok()?;
    u32::try_from(balance.count().max(0)).ok()
}

/// Drains bounded per-tick telemetry from the `#1485` opt-in `ParityMode::Off` services
/// (`UnboundDelegateNoOp`, `DeferredReattachQueue`, `CollisionFilterUpdateQueue`,
/// `CollisionSizeTouchStub`, `RenderHookNoOpState`; **UNVERIFIED** in the running game).
///
/// **`ParityMode::Reference` invariance:** returns [`OffServiceDrainTelemetry::default`] immediately
/// with zero borrows or mutations whenever `vm.parity != ParityMode::Off`. Never panics even if a
/// service is transiently borrowed.
pub fn drain_off_service_telemetry(vm: &Vm) -> OffServiceDrainTelemetry {
    if vm.parity != ParityMode::Off {
        return OffServiceDrainTelemetry::default();
    }
    let mut out = OffServiceDrainTelemetry::default();
    if let Some(svc) = vm.service::<ow_vm::interp::UnboundDelegateNoOp>()
        && let Ok(mut guard) = svc.try_borrow_mut()
    {
        out.unbound_delegate_drained = guard.drain().len() as u64;
        out.unbound_delegate_dropped = guard.dropped_records();
        out.unbound_delegate_unbound_total = guard.unbound_calls();
        out.unbound_delegate_pending_kill_total = guard.pending_kill_calls();
    }
    if let Some(svc) = vm.service::<ow_world::world::component_setters::DeferredReattachQueue>()
        && let Ok(mut guard) = svc.try_borrow_mut()
    {
        out.deferred_reattach_drained = guard.drain().len() as u64;
        out.deferred_reattach_dropped = guard.dropped_records();
    }
    if let Some(svc) = vm.service::<ow_world::world::collision_setters::CollisionFilterUpdateQueue>()
        && let Ok(mut guard) = svc.try_borrow_mut()
    {
        out.collision_filter_drained = guard.drain().len() as u64;
        out.collision_filter_dropped = guard.dropped_records();
    }
    if let Some(svc) = vm.service::<ow_world::world::proxy_natives::CollisionSizeTouchStub>()
        && let Ok(mut guard) = svc.try_borrow_mut()
    {
        out.collision_size_touch_drained = guard.drain().len() as u64;
        out.collision_size_touch_dropped = guard.dropped_records();
    }
    out.render_hook_noop_installed = vm
        .service::<ow_world::world::render_hooks::RenderHookNoOpState>()
        .is_some();
    out
}

/// One host-resolved projectile, splash, Tediore throw, or elemental DOT damage event bridged from
/// [`crate::play::PlayWorld`] into [`GameplayWorld`] so live VM enemy pawns take real damage, die, trigger
/// Second Wind recovery, drop loot, and advance Fire Mission kill counters (lane A1/A3; **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct HostProjectileDamage {
    /// Target actor path matching [`WorldPawnSnapshot::actor.path`].
    pub target_path: String,
    /// Pre-scaled finite positive damage (element surface mult, Slag 2x, crit mult already applied).
    pub damage: f64,
    /// True when the impact struck a critical hit zone.
    pub is_crit: bool,
    /// Damage element carried by the projectile, splash, Tediore throw, or elemental DOT tick.
    pub element: crate::weapon_firing_data::DamageElement,
}

/// Structured, strictly `Send` command queued via [`GameplayStep::queue_command`] /
/// [`GameplayStep::step_gameplay_with_commands`] for [`GameplayWorld`] to execute deterministically at the
/// start of its next tick (`ParityMode::Off` only; **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameplayStepCmd {
    /// Enable or disable a brush collision source tag on both the host `CollisionWorld` and the shared
    /// `LevelCollision` (`LevelCollisionProvider`, e.g. animated doors/gates).
    SetCollisionSourceEnabled { source: u32, enabled: bool },
    /// Enable or disable a cooked `DynamicBlockingVolume` by actor path or leaf name on the shared
    /// `LevelCollision` (`LevelCollisionProvider`).
    SetDynamicBlockingVolumeEnabled { actor_path: String, enabled: bool },
    /// Start (accept) a cooked mission registered in [`WorldMissionBridge`] by full path, export path,
    /// mission name, or leaf suffix (case-insensitive).
    StartMission { mission_key: String },
    /// Advance an objective on a registered cooked mission in [`WorldMissionBridge`].
    UpdateMissionObjective {
        mission_key: String,
        objective_name: String,
        bit: i32,
    },
    /// Turn in and complete a [`MissionStatus::ReadyToTurnIn`] mission in [`WorldMissionBridge`].
    CompleteMission { mission_key: String },
    /// Evaluate an interactive actor's cooked `BehaviorProviderDefinition` (`OnUsedBy`/`UsedBy`) via
    /// [`WorldMissionBridge`]. Resolves `provider_path` when supplied, otherwise reuses a cached provider
    /// for `actor_path` or reads `BehaviorProvider`/`BehaviorProviderDefinition` from the live VM actor.
    EvaluateInteractiveUse {
        actor_path: String,
        provider_path: Option<String>,
    },
    /// Fire a named event on a registered actor's `BehaviorProviderDefinition` in [`WorldMissionBridge`].
    FireBehaviorEvent { actor_path: String, event_name: String },
    /// Synchronize the live Golden Key count into the VM's [`ow_vm::api::GoldenKeyBalance`] service
    /// (`ParityMode::Off` only; **UNVERIFIED**).
    SetGoldenKeys { count: u32 },
}

/// Per-fixed-tick request sent from `PlayWorld` to [`GameplayStep`] (strictly `Send`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct GameplayStepRequest {
    pub step: u64,
    pub dt: f32,
    pub mover_location: V3,
    pub mover_rotation: Rotator,
    pub mover_velocity: V3,
    pub eye: V3,
    pub fire_held: bool,
    pub reload_pressed: bool,
    pub interact_pressed: bool,
    pub phaselock_pressed: bool,
    pub fly_active: bool,
    /// Optional newly equipped weapon from Maya's 4-slot loadout (`PlayLoadout`) replacing `GameplayWorld::gun`
    /// on slot switch (lane G4; UNVERIFIED).
    pub swap_gun: Option<Gun>,
    /// Pending dynamic collision-source enable/disable toggles from host doors (`(source, enabled)`, lane I1).
    pub collision_toggles: Vec<(u32, bool)>,
    /// Pending host-resolved projectile, splash, Tediore throw, and elemental DOT hits targeting live VM pawns
    /// (lane A1/A3; UNVERIFIED).
    pub host_projectile_hits: Vec<HostProjectileDamage>,
}

impl Default for GameplayStepRequest {
    fn default() -> Self {
        Self {
            step: 0,
            dt: 0.0,
            mover_location: [0.0; 3],
            mover_rotation: Rotator::new(0, 0, 0),
            mover_velocity: [0.0; 3],
            eye: [0.0; 3],
            fire_held: false,
            reload_pressed: false,
            interact_pressed: false,
            phaselock_pressed: false,
            fly_active: false,
            swap_gun: None,
            collision_toggles: Vec::new(),
            host_projectile_hits: Vec::new(),
        }
    }
}

/// Per-fixed-tick reply returned from [`GameplayStep`] to `PlayWorld` (strictly `Send`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct GameplayStepReply {
    pub world_frame: WorldFrame,
    pub pawn_snapshots: Vec<WorldPawnSnapshot>,
    /// Live `(actor.path, current_health, max_health)` read from VM enemy `HealthPool`s so `PlayWorld`'s
    /// `HostTargetRegistry` mirrors real VM enemy health instead of a fixed 100-HP stand-in (lane A1/A3).
    pub pawn_health: Vec<(String, f32, f32)>,
    pub down_state: HostDownState,
    pub down_constraints: DownConstraints,
    pub respawn_handoff: Option<RespawnHandoff>,
    pub authoritative_teleport: Option<([f32; 3], Rotator)>,
    pub shot: Option<Shot>,
    pub shot_label: Option<String>,
    /// Per-pellet `(end_point, optional_hit_normal)` for spawning 3D tracers and impact sparks (lane G4; UNVERIFIED).
    pub pellet_impacts: Vec<([f32; 3], Option<[f32; 3]>)>,
    /// Normalized reload progress (`0.0..=1.0`) while active, or `None` when not reloading (lane G4; UNVERIFIED).
    pub reload_progress: Option<f32>,
    pub combat_hits: u64,
    pub combat_kills: u64,
    pub interact_used: bool,
    pub phaselock_cast: bool,
    pub arms_trigger: Option<ArmsAction>,
    pub hud: HudSnapshot,
    pub ui: Option<UiSnapshot>,
    /// Active Matinee presentation outputs (director camera, fade, slomo, color scale, anim controls, AkEvents,
    /// material scalars) evaluated during this tick (`Phase 2B`; UNVERIFIED).
    pub matinee_presentation: crate::world::matinee::MatineePresentationFrame,
    /// Kismet-triggered dialog commands carrying exact cooked `AkEvent.ShortId`s (`Phase 2B`; UNVERIFIED).
    pub kismet_dialogs: Vec<ow_mission::kismet::KismetDialogCommand>,
    /// Active Kismet `SeqAct_CameraFade` state (`Phase 2B`; UNVERIFIED).
    pub kismet_camera_fade: Option<ow_mission::kismet::KismetCameraFadeState>,
    /// Generic Kismet population commands emitted during this tick (`Phase 2B`; UNVERIFIED).
    pub kismet_population_cmds: Vec<ow_mission::kismet::KismetPopulationCommand>,
    /// Generic Kismet scripted-AI / behavior commands emitted during this tick (`Phase 2B`; UNVERIFIED).
    pub kismet_ai_cmds: Vec<ow_mission::kismet::KismetAiCommand>,
    /// Generic Kismet mission commands emitted during this tick (`Phase 2B`; UNVERIFIED).
    pub kismet_mission_cmds: Vec<ow_mission::kismet::KismetMissionCommand>,
    /// Generic Kismet door/mover commands emitted during this tick (`Phase 2B`; UNVERIFIED).
    pub kismet_door_cmds: Vec<ow_mission::kismet::KismetDoorCommand>,
    /// Dynamic `DynamicBlockingVolume` collision toggles emitted by Kismet during this tick (Wave G2-1; UNVERIFIED).
    pub kismet_collision_toggles: Vec<crate::world::kismet_runtime::KismetCollisionToggleCommand>,
    /// Dynamic actor visibility overrides (`(actor_path, visible)`) emitted by `SeqAct_ToggleHidden` and
    /// `InterpTrackVisibility` during this tick (Wave A1-1 / A2-1; UNVERIFIED).
    pub visibility_overrides: Vec<(String, bool)>,
    /// Instance-data switch updates emitted by `Behavior_ChangeInstanceDataSwitch` (e.g. `ShovelSwitch = 1 -> 0`;
    /// Wave A1-1 / A2-1; UNVERIFIED).
    pub switch_commands: Vec<crate::world::kismet_runtime::KismetSwitchCommand>,
    /// Actor attachment/detachment commands emitted by `Engine.SeqAct_AttachToActor` (Wave A1-1 / A2-1; UNVERIFIED).
    pub attachment_commands: Vec<crate::world::kismet_runtime::KismetAttachmentCommand>,
    /// Active cinematic mode state toggled by `Engine.SeqAct_ToggleCinematicMode` (Wave A1-1 / A2-1; UNVERIFIED).
    pub cinematic_mode: Option<bool>,
    /// Active player input lock state toggled by `Engine.SeqAct_ToggleInput` (Wave A1-1 / A2-1; UNVERIFIED).
    pub input_locked: Option<bool>,
    /// Bounded Kismet runtime telemetry snapshot (`Phase 2B`; UNVERIFIED).
    pub kismet_diagnostics: ow_mission::kismet::KismetRuntimeDiagnostics,
    /// Bounded cooked mission lifecycle events drained from [`WorldMissionBridge`] during this tick
    /// (Wave A3; **UNVERIFIED**).
    pub mission_events: Vec<MissionBridgeEvent>,
    /// Bounded interactive `BehaviorProviderDefinition` dispatch effects drained from [`WorldMissionBridge`]
    /// during this tick (Wave A3; **UNVERIFIED**).
    pub behavior_effects: Vec<BehaviorDispatchEffect>,
    /// Active and ready-to-turn-in cooked mission snapshots read from [`WorldMissionBridge`] after this tick
    /// (Wave A3; **UNVERIFIED**).
    pub active_missions: Vec<ActiveMissionSnapshot>,
    /// Bounded per-tick telemetry drained from the `#1485` opt-in `ParityMode::Off` VM/world services
    /// (Wave 33; **UNVERIFIED**).
    pub off_service_telemetry: OffServiceDrainTelemetry,
    pub diagnostics: Vec<GameplayStop>,
}

impl Default for GameplayStepReply {
    fn default() -> Self {
        Self {
            world_frame: WorldFrame::default(),
            pawn_snapshots: Vec::new(),
            pawn_health: Vec::new(),
            down_state: HostDownState::default(),
            down_constraints: DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false),
            respawn_handoff: None,
            authoritative_teleport: None,
            shot: None,
            shot_label: None,
            pellet_impacts: Vec::new(),
            reload_progress: None,
            combat_hits: 0,
            combat_kills: 0,
            interact_used: false,
            phaselock_cast: false,
            arms_trigger: None,
            hud: HudSnapshot::default(),
            ui: None,
            matinee_presentation: crate::world::matinee::MatineePresentationFrame::default(),
            kismet_dialogs: Vec::new(),
            kismet_camera_fade: None,
            kismet_population_cmds: Vec::new(),
            kismet_ai_cmds: Vec::new(),
            kismet_mission_cmds: Vec::new(),
            kismet_door_cmds: Vec::new(),
            kismet_collision_toggles: Vec::new(),
            visibility_overrides: Vec::new(),
            switch_commands: Vec::new(),
            attachment_commands: Vec::new(),
            cinematic_mode: None,
            input_locked: None,
            kismet_diagnostics: ow_mission::kismet::KismetRuntimeDiagnostics::default(),
            mission_events: Vec::new(),
            behavior_effects: Vec::new(),
            active_missions: Vec::new(),
            off_service_telemetry: OffServiceDrainTelemetry::default(),
            diagnostics: Vec::new(),
        }
    }
}

// Cross-thread request/reply boundary must remain `Send` (decision D18).
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<HostProjectileDamage>();
    is_send::<FirstHourOffServiceReport>();
    is_send::<OffServiceDrainTelemetry>();
    is_send::<GameplayStepCmd>();
    is_send::<GameplayStepRequest>();
    is_send::<GameplayStepReply>();
    is_send::<MissionBridgeEvent>();
    is_send::<BehaviorDispatchEffect>();
    is_send::<ActiveMissionSnapshot>();
    is_send::<ObjectiveProgressSnapshot>();
    is_send::<crate::world::matinee::MatineePresentationFrame>();
    is_send::<ow_mission::kismet::KismetDialogCommand>();
    is_send::<ow_mission::kismet::KismetCameraFadeState>();
    is_send::<ow_mission::kismet::KismetPopulationCommand>();
    is_send::<ow_mission::kismet::KismetAiCommand>();
    is_send::<ow_mission::kismet::KismetMissionCommand>();
    is_send::<ow_mission::kismet::KismetDoorCommand>();
    is_send::<crate::world::kismet_runtime::KismetCollisionToggleCommand>();
    is_send::<crate::world::kismet_runtime::KismetSwitchCommand>();
    is_send::<crate::world::kismet_runtime::KismetAttachmentCommand>();
    is_send::<ow_mission::kismet::KismetRuntimeDiagnostics>();
};

/// Synchronous or threaded Wave-2 gameplay step interface consumed by [`crate::play::PlayWorld`].
pub trait GameplayStep {
    fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply;
    fn initial_frame(&self) -> WorldFrame;
    fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot>;
    fn initial_down_constraints(&self) -> DownConstraints;
    fn initial_hud(&self) -> HudSnapshot;
    fn initial_ui(&self) -> Option<UiSnapshot>;
    /// Returns `true` when this gameplay backend has a live, non-halted VM `KismetRuntime`
    /// executing cooked map sequences (`Phase 4A`; **UNVERIFIED**).
    fn initial_kismet_active(&self) -> bool {
        false
    }
    /// Active cooked missions captured at bring-up from [`WorldMissionBridge`] (Wave A3; **UNVERIFIED**).
    fn initial_active_missions(&self) -> Vec<ActiveMissionSnapshot> {
        Vec::new()
    }
    /// Seeds a one-shot white camera fade (`alpha` in `0.0..=1.0`, typically `1.0` on fresh
    /// new-game `Glacial_P` entry) into the backend's `KismetRuntime` so `SeqAct_CameraFade_2`
    /// fades cleanly from white `1.0 -> 0.0` over `5.0 s` (Wave G2-1; **UNVERIFIED**).
    fn seed_white_camera_fade(&mut self, _alpha: f32) {}
    /// Fires `Engine.SeqEvent_Touch` on an actor resolved by full path or leaf name (Wave G2-1; **UNVERIFIED**).
    fn fire_kismet_touch_actor(&mut self, _actor_name: &str) {}
    /// Fires `Engine.SeqEvent_Used` on an actor resolved by full path or leaf name (Wave G2-1; **UNVERIFIED**).
    fn fire_kismet_used_actor(&mut self, _actor_name: &str) {}
    /// Queues a structured [`GameplayStepCmd`] to execute at the start of the next gameplay step
    /// (Wave A3; **UNVERIFIED**).
    fn queue_command(&mut self, _cmd: GameplayStepCmd) {}
    /// Synchronizes a live Golden Key balance update into the backend VM's [`ow_vm::api::GoldenKeyBalance`]
    /// service when installed (`ParityMode::Off` only; **UNVERIFIED**).
    fn sync_golden_keys(&mut self, _count: u32) {}
    /// Queues a batch of structured [`GameplayStepCmd`]s and immediately steps `req` (Wave A3; **UNVERIFIED**).
    fn step_gameplay_with_commands(
        &mut self,
        req: &GameplayStepRequest,
        commands: &[GameplayStepCmd],
    ) -> GameplayStepReply {
        for cmd in commands {
            self.queue_command(cmd.clone());
        }
        self.step_gameplay(req)
    }
}

/// Initial state snapshot captured right after constructing a [`GameplayWorld`].
#[derive(Debug, Clone)]
pub struct InitialGameplayState {
    pub frame: WorldFrame,
    pub pawn_snapshots: Vec<WorldPawnSnapshot>,
    pub down_constraints: DownConstraints,
    pub hud: HudSnapshot,
    pub ui: Option<UiSnapshot>,
    /// True when the underlying `World` has a live, non-halted `KismetRuntime` with indexed or
    /// bring-up `GameSequences` (`Phase 4A`; **UNVERIFIED**).
    pub kismet_active: bool,
    /// Active cooked mission snapshots captured from [`WorldMissionBridge`] at bring-up (Wave A3; **UNVERIFIED**).
    pub active_missions: Vec<ActiveMissionSnapshot>,
}

/// Generation-tracked cache of actors partitioned by gameplay role so 60 Hz ticks avoid rescanning all map
/// actors repeatedly or allocating `class_path()` strings on every trigger check.
#[derive(Default)]
struct ActorListCache {
    valid: bool,
    generation: u64,
    list_len: usize,
    list_tail: Option<ObjRef>,
    pawn_class: Option<ow_object::ids::ClassId>,
    pickup_class: Option<ow_object::ids::ClassId>,
    cached_triggers: Vec<ObjRef>,
    cached_pawns: Vec<ObjRef>,
    cached_pickups: Vec<ObjRef>,
    /// Live pawns (`false`) and pickups (`true`) in exact `Actors::list` order for fused snapshot readback.
    cached_snapshot_actors: Vec<(ObjRef, bool)>,
}

/// Unified `!Send` gameplay world driving `ow_world::World` plus all Wave-1 host gameplay subsystems in
/// `ParityMode::Off` (module documentation).
pub struct GameplayWorld {
    world: World,
    collision: Rc<CollisionWorld>,
    level_collision_provider: Option<Arc<LevelCollisionProvider>>,
    mission_bridge: Rc<RefCell<WorldMissionBridge>>,
    pending_commands: VecDeque<GameplayStepCmd>,
    ai: HostAiRuntime,
    ai_globals: Option<ObjRef>,
    gun: Gun,
    weapon_override: bool,
    resolved_weapon_obj: Option<ObjRef>,
    combat_ctx: CombatHitContext,
    interact: HostInteract,
    interactive_targets: Vec<InteractiveTarget>,
    phaselock_skill: Option<ObjRef>,
    phaselock_cooldown_pool: Option<ObjRef>,
    fire_mission: Option<FireMissionSlice>,
    completed_missions: DetSet<String>,
    down: DownController,
    ui: HeadlessUiHost,
    player_controller_override: Option<ObjRef>,
    player_pawn_override: Option<ObjRef>,
    world_frame: WorldFrame,
    last_interact_status: Option<String>,
    last_mission_status: Option<String>,
    last_phaselock: Option<PhaselockHudState>,
    phaselock_fizzle_remaining: f32,
    phaselock_fizzle_pool_remaining: f32,
    phaselock_fizzle_pool_max: f32,
    last_arms_action: Option<ArmsAction>,
    startup_diagnostics: Vec<GameplayStop>,
    touched_trigger_actors: DetSet<ObjRef>,
    actor_cache: RefCell<ActorListCache>,
}

impl GameplayWorld {
    /// Creates a new `GameplayWorld` in `ParityMode::Off`, installing `HostAiRuntime` (`SharedHostAiSenses` +
    /// `NavLocomotion`) and the headless `RuffleMoviePlayer` `MovieService` on `world.vm`.
    ///
    /// Refuses `ParityMode::Reference` write-free and load-free with `NotYet::not_read`.
    pub fn new(
        mut world: World,
        collision: CollisionWorld,
        nav_map: NavMap,
        gun: Gun,
        weapon_override: bool,
    ) -> Result<Self, VmError> {
        if world.vm.parity != ParityMode::Off {
            return Err(NotYet::not_read(
                "GameplayWorld requires ParityMode::Off (Reference behaviour unchanged)",
                RECORD,
            )
            .into());
        }
        let collision = Rc::new(collision);
        let nav_map = Rc::new(nav_map);
        let ai = HostAiRuntime::new(Rc::clone(&collision), nav_map);
        let mut startup_diagnostics = Vec::new();

        let ai_globals = world
            .query()
            .try_borrow()
            .ok()
            .and_then(|q| q.globals());
        if let Some(globals) = ai_globals
            && let Err(e) = ai.install_into_vm(&mut world.vm, globals)
        {
            startup_diagnostics.push(vm_stop(0, "ai_install", &e));
        }

        if world.vm.service::<ow_ui::movie::MovieService>().is_none()
            && let Err(e) = install_headless_movie_service(&mut world.vm)
        {
            startup_diagnostics.push(vm_stop(0, "ui_service_install", &e));
        }

        if let Err(e) = register_gameplay_presentation_natives(&mut world.vm) {
            startup_diagnostics.push(vm_stop(0, "presentation_natives", &e));
        }

        // Install all opt-in `ParityMode::Off` First-Hour core fallback services across
        // `ow-vm`, `ow-world`, `ow-combat`, `ow-inventory`, `ow-mission`, `ow-behavior`, and `ow-skills`
        // (idempotent; Reference already refused above; UNVERIFIED).
        let off_services = install_first_hour_off_mode_services(&mut world.vm, DEFAULT_INITIAL_GOLDEN_KEYS);
        for (service_name, err_msg) in off_services.errors {
            startup_diagnostics.push(GameplayStop {
                step: 0,
                subsystem: "off_services_install".into(),
                not_yet: false,
                partial_writes: false,
                message: format!("{service_name}: {err_msg}"),
            });
        }

        let mission_bridge = match world_mission_bridge(&world.vm) {
            Some(existing) => existing,
            None => {
                let fresh = Rc::new(RefCell::new(WorldMissionBridge::new()));
                if let Err(msg) = install_world_mission_bridge(&mut world, Rc::clone(&fresh)) {
                    startup_diagnostics.push(GameplayStop {
                        step: 0,
                        subsystem: "mission_bridge_install".into(),
                        not_yet: false,
                        partial_writes: false,
                        message: msg,
                    });
                }
                fresh
            }
        };

        let interact = HostInteract::new(Rc::clone(&collision))
            .with_phaselock_auto_aim(crate::loadout::phaselock_auto_aim())
            .unwrap_or_else(|_| HostInteract::new(Rc::clone(&collision)));
        let down = DownController::default();
        let ui = HeadlessUiHost::new();

        let mut gw = Self {
            world,
            collision,
            level_collision_provider: None,
            mission_bridge,
            pending_commands: VecDeque::new(),
            ai,
            ai_globals,
            gun,
            weapon_override,
            resolved_weapon_obj: None,
            combat_ctx: CombatHitContext::default(),
            interact,
            interactive_targets: Vec::new(),
            phaselock_skill: None,
            phaselock_cooldown_pool: None,
            fire_mission: None,
            completed_missions: DetSet::new(),
            down,
            ui,
            player_controller_override: None,
            player_pawn_override: None,
            world_frame: WorldFrame::default(),
            last_interact_status: None,
            last_mission_status: None,
            last_phaselock: None,
            phaselock_fizzle_remaining: 0.0,
            phaselock_fizzle_pool_remaining: 0.0,
            phaselock_fizzle_pool_max: crate::loadout::PHASELOCK_COOLDOWN_SECONDS,
            last_arms_action: None,
            startup_diagnostics,
            touched_trigger_actors: DetSet::new(),
            actor_cache: RefCell::new(ActorListCache::default()),
        };
        gw.refresh_initial_handles();
        Ok(gw)
    }

    fn refresh_initial_handles(&mut self) {
        let (_, pawn) = self.resolve_player_handles();
        if let Some(p) = pawn {
            let _ = self.ai.register_player(p, Some(self.down.config().standing_eye_height));
            if !self.weapon_override
                && let Ok(eq) = resolve_equipped_weapon(&self.world, p)
            {
                self.resolved_weapon_obj = Some(eq.weapon);
                self.gun = Gun::new(Ok(eq.stats));
            }
        }
        let _ = self.read_back_world_frame();
    }

    /// Installs a shared 3D [`LevelCollision`] onto `world.vm` via [`LevelCollisionProvider`] so live
    /// `ow-world` pawns execute real 3D `physWalking`, `physFalling`, and `physNavMeshWalking` during world
    /// ticks instead of deferring to `NotYet` (Wave A3; **UNVERIFIED**).
    ///
    /// Also installs a default Off-mode `run_physics_step_with_matinee` hook ONLY if the underlying [`World`]
    /// does not yet have one (for example synthetic worlds built via `World::new`); any pre-installed
    /// physics step (such as `build_installed`'s Matinee-backed hook) is preserved untouched because
    /// `World::set_physics_step` is strictly set-once (`VmError::Registration { reason: "already set" }`).
    pub fn install_level_collision(
        &mut self,
        collision: Arc<RwLock<LevelCollision>>,
    ) -> Result<(), VmError> {
        self.install_level_collision_inner(collision, true)
    }

    fn install_level_collision_inner(
        &mut self,
        collision: Arc<RwLock<LevelCollision>>,
        install_default_physics_if_unset: bool,
    ) -> Result<(), VmError> {
        if self.world.vm.parity != ParityMode::Off {
            return Err(NotYet::not_read(
                "GameplayWorld::install_level_collision requires ParityMode::Off (Reference unchanged)",
                RECORD,
            )
            .into());
        }
        let provider = install_level_collision_provider(&mut self.world, collision)
            .map_err(|msg| bad_sync("install_level_collision", msg))?;
        self.level_collision_provider = Some(provider);
        if install_default_physics_if_unset {
            let bindings = Rc::new(MatineeBindings::default());
            let matinee_rt = Rc::new(RefCell::new(
                crate::world::matinee::MatineeRuntime::default().with_live_play_diagnostics(true),
            ));
            match self
                .world
                .set_physics_step(Rc::new(move |vm: &mut Vm, actor: ObjRef, dt: f32| {
                    let rt = matinee_rt
                        .try_borrow()
                        .map_err(|_| VmError::ServiceBorrowed("MatineeRuntime"))?;
                    run_physics_step_with_matinee(vm, actor, dt, &bindings, &rt)
                })) {
                Ok(()) => {}
                // `World::set_physics_step` is set-once: preserve any already-installed hook (e.g.
                // `build_installed`'s live Matinee-backed physics step) untouched.
                Err(WorldError::Vm(VmError::Registration {
                    reason: "already set",
                    ..
                })) => {}
                Err(WorldError::Vm(e)) => return Err(e),
                Err(other) => return Err(bad_sync("install_level_collision", other.to_string())),
            }
        }
        Ok(())
    }

    /// Builder companion to [`Self::install_level_collision`] (optional, non-breaking default is `None`).
    pub fn with_level_collision(
        mut self,
        collision: Arc<RwLock<LevelCollision>>,
    ) -> Result<Self, VmError> {
        self.install_level_collision(collision)?;
        Ok(self)
    }

    /// Shared handle to the installed 3D [`LevelCollision`], if configured.
    pub fn level_collision(&self) -> Option<&Arc<RwLock<LevelCollision>>> {
        self.level_collision_provider.as_ref().map(|p| p.collision())
    }

    /// Shared handle to the installed [`LevelCollisionProvider`], if configured.
    pub fn level_collision_provider(&self) -> Option<&Arc<LevelCollisionProvider>> {
        self.level_collision_provider.as_ref()
    }

    /// Shared handle to the live [`WorldMissionBridge`] installed on `world.vm`.
    pub fn mission_bridge(&self) -> &Rc<RefCell<WorldMissionBridge>> {
        &self.mission_bridge
    }

    /// Hydrates BOTH [`WorldMissionBridge`] (completed/active/ready-to-turn-in mission statuses &
    /// objective counts) AND [`crate::world::kismet_runtime::KismetRuntime`]
    /// (`ReloadHydrationContext` suppressing fresh-entry `LevelStartup` cinematics on mid-chapter
    /// `Continue`) from `campaign` BEFORE the first `KismetRuntime::tick()` (`UNVERIFIED`).
    pub fn hydrate_from_campaign_save(
        &mut self,
        map_name: &str,
        campaign: &ow_save::CampaignSaveState,
    ) -> usize {
        let hydrated = if let Ok(mut bridge) = self.mission_bridge.try_borrow_mut() {
            let count = bridge.hydrate_from_campaign_save(campaign);
            for key in bridge.completed_missions() {
                self.completed_missions.insert(key.clone());
            }
            count
        } else {
            0
        };
        let ctx =
            crate::world::kismet_runtime::ReloadHydrationContext::from_campaign_save(map_name, campaign);
        if let Some(rt) = crate::world::kismet_runtime::kismet_runtime_of(&self.world.vm)
            && let Ok(mut guard) = rt.try_borrow_mut()
        {
            guard.set_mid_chapter_reload(ctx);
        }
        hydrated
    }

    /// Applies a pre-resolved checkpoint/station spawn `(location, rotation)` to the live VM
    /// player pawn and controller before the first tick so `GameplayWorld` starts at the exact
    /// same checkpoint as `PlayWorld` (`UNVERIFIED` host spawn sync).
    pub fn set_initial_player_spawn_pose(&mut self, location: [f32; 3], rotation: Rotator) -> bool {
        if !location.iter().all(|c| c.is_finite()) {
            return false;
        }
        let (ctrl, pawn) = self.resolve_player_handles();
        let Some(p) = pawn else {
            return false;
        };
        if push_mover_pose(&mut self.world.vm, p, ctrl, location, rotation, [0.0, 0.0, 0.0]).is_ok() {
            let _ = self.read_back_world_frame();
            true
        } else {
            false
        }
    }

    /// Discovers and registers cooked `MissionDefinition` entries from `packages` into the installed
    /// [`WorldMissionBridge`] (panic-free, bounded).
    pub fn register_loaded_level_missions(
        &mut self,
        packages: &LoadedLevelPackages,
    ) -> MissionDiscoveryReport {
        let Ok(mut bridge) = self.mission_bridge.try_borrow_mut() else {
            return MissionDiscoveryReport::default();
        };
        bridge.register_from_loaded_packages(&mut self.world.vm, packages)
    }

    /// Captures [`LoadedLevelPackages`] from `self.world` + `summary` and registers every decodable cooked
    /// `MissionDefinition` into [`WorldMissionBridge`] (panic-free, bounded).
    pub fn register_world_missions_from_summary(
        &mut self,
        summary: &LoadSummary,
    ) -> MissionDiscoveryReport {
        let packages = LoadedLevelPackages::from_world(&self.world, summary);
        self.register_loaded_level_missions(&packages)
    }

    /// Queues a structured [`GameplayStepCmd`] to execute at the start of the next tick (bounded by
    /// [`MAX_PENDING_STEP_COMMANDS`]).
    pub fn queue_command(&mut self, cmd: GameplayStepCmd) {
        if self.pending_commands.len() >= MAX_PENDING_STEP_COMMANDS {
            self.pending_commands.pop_front();
        }
        self.pending_commands.push_back(cmd);
    }

    /// Number of queued [`GameplayStepCmd`] commands awaiting the next tick.
    pub fn pending_command_count(&self) -> usize {
        self.pending_commands.len()
    }

    /// Discards any queued [`GameplayStepCmd`] commands without executing them (**UNVERIFIED**
    /// map-transition hygiene helper).
    pub fn clear_pending_commands(&mut self) {
        self.pending_commands.clear();
    }

    /// Clears transient per-map command, trigger-overlap, interaction/Phaselock status, and
    /// startup diagnostic state cleanly across map transitions while preserving the installed
    /// [`LevelCollisionProvider`] and [`WorldMissionBridge`] (**UNVERIFIED** host lifecycle helper).
    pub fn reset_transient_state_for_map_transition(&mut self) {
        self.pending_commands.clear();
        self.touched_trigger_actors.clear();
        self.last_interact_status = None;
        self.last_mission_status = None;
        self.last_phaselock = None;
        self.phaselock_fizzle_remaining = 0.0;
        self.phaselock_fizzle_pool_remaining = 0.0;
        self.last_arms_action = None;
        self.startup_diagnostics.clear();
        self.actor_cache.borrow_mut().valid = false;
    }

    /// Sets explicit player controller and pawn handles (useful for synthetic tests without full map bring-up).
    pub fn with_player_handles(mut self, controller: Option<ObjRef>, pawn: Option<ObjRef>) -> Self {
        self.player_controller_override = controller;
        self.player_pawn_override = pawn;
        self.refresh_initial_handles();
        self
    }

    /// Installs a custom [`DownConfig`] (validated write-free).
    pub fn with_down_config(mut self, config: DownConfig) -> Result<Self, DownHostError> {
        self.down = DownController::new(config)?;
        Ok(self)
    }

    /// Supplies default combat dispatch context (e.g. damage type / damage source / firing mode).
    pub fn with_combat_context(mut self, ctx: CombatHitContext) -> Self {
        self.combat_ctx = ctx;
        self
    }

    /// Configures explicit Phaselock skill and/or cooldown pool handles.
    pub fn with_phaselock(mut self, skill: Option<ObjRef>, cooldown_pool: Option<ObjRef>) -> Self {
        self.phaselock_skill = skill;
        self.phaselock_cooldown_pool = cooldown_pool;
        self
    }

    /// Configures the horizontal world field of view (degrees at 16:9, clamped to `MIN_FOV_DEG..=MAX_FOV_DEG`)
    /// used by `GameplayWorld`'s Phaselock auto-aim targeting so it matches `PlayWorld` and `PlayDrawer` (lane F2).
    pub fn with_fov_deg(mut self, fov_deg: f64) -> Self {
        let vfov = crate::play::vertical_fov_deg_for(fov_deg);
        if let Ok(updated) = self.interact.clone().with_vertical_fov_deg(vfov) {
            self.interact = updated;
        }
        self
    }

    /// Read-only view of the configured [`HostInteract`] facade.
    pub fn interact(&self) -> &HostInteract {
        &self.interact
    }

    /// Attaches a [`FireMissionSlice`] for Links 10-12 interactive mission progression.
    pub fn with_fire_mission(mut self, slice: FireMissionSlice) -> Self {
        self.last_mission_status = Some(format!("{:?}", slice.mission().status()));
        self.fire_mission = Some(slice);
        self
    }

    pub fn register_interactive(&mut self, target: InteractiveTarget) {
        self.interactive_targets.push(target);
    }

    pub fn register_ai_pawn(&mut self, reg: AiPawnRegistration) -> Result<(), AiHostError> {
        self.ai.register_ai_pawn(reg)
    }

    pub fn request_ai_path(&mut self, pawn: ObjRef, dest: V3) -> Result<bool, VmError> {
        self.ai.request_path(&self.world.vm, pawn, dest)
    }

    pub fn load_ui_movie(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        self.ui.load_movie(descriptor)
    }

    pub fn watch_ui_variable(&mut self, handle: MovieHandle, path: impl Into<String>) {
        self.ui.watch_variable(handle, path);
    }

    pub fn ui_mut(&mut self) -> &mut HeadlessUiHost {
        &mut self.ui
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    pub fn ai(&self) -> &HostAiRuntime {
        &self.ai
    }

    pub fn ai_mut(&mut self) -> &mut HostAiRuntime {
        &mut self.ai
    }

    pub fn down(&self) -> &DownController {
        &self.down
    }

    pub fn gun(&self) -> &Gun {
        &self.gun
    }

    /// Synchronizes a live Golden Key balance into the VM's [`ow_vm::api::GoldenKeyBalance`] service
    /// (`ParityMode::Off` only; **UNVERIFIED**).
    pub fn sync_golden_keys(&self, count: u32) -> bool {
        sync_golden_key_balance(&self.world.vm, count)
    }

    /// Reads the current Golden Key balance from the VM's [`ow_vm::api::GoldenKeyBalance`] service
    /// (`ParityMode::Off` only; **UNVERIFIED**).
    pub fn golden_key_balance(&self) -> Option<u32> {
        read_golden_key_balance(&self.world.vm)
    }

    /// Seeds a full-screen white camera fade alpha (`0.0..=1.0`, e.g. `1.0` on new-game `Glacial_P` entry)
    /// into the installed VM `KismetRuntime` so `SeqAct_CameraFade_2` fades smoothly from white `1.0 -> 0.0`
    /// over `5.0 s` (Wave G2-1; **UNVERIFIED**).
    pub fn seed_white_camera_fade(&mut self, alpha: f32) {
        if let Some(rt) = crate::world::kismet_runtime::kismet_runtime_of(&self.world.vm)
            && let Ok(mut guard) = rt.try_borrow_mut()
        {
            guard.seed_white_camera_fade(alpha);
        }
    }

    fn resolve_actor_by_path_or_leaf(&self, needle: &str) -> Option<ObjRef> {
        let trimmed = needle.trim();
        if trimmed.is_empty() {
            return None;
        }
        let leaf = trimmed.rsplit(['.', ':']).next().unwrap_or(trimmed);
        let actors = ow_world::actors::actors_of(&self.world.vm).ok()?;
        let guard = actors.try_borrow().ok()?;
        let list = guard.list().to_vec();
        drop(guard);
        for o in list {
            let Ok(obj) = self.world.vm.space.heap.get(o) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            let lbl = object_label(&self.world.vm, o);
            let lbl_leaf = lbl.rsplit(['.', ':']).next().unwrap_or(&lbl);
            if lbl.eq_ignore_ascii_case(trimmed) || lbl_leaf.eq_ignore_ascii_case(leaf) {
                return Some(o);
            }
        }
        None
    }

    /// Refreshes the cached trigger/pawn/pickup actor slices in a single pass whenever `Actors::list`
    /// generation, length, tail handle, or class ids change.
    fn refresh_actor_cache(&self) -> Result<(), VmError> {
        let vm = &self.world.vm;
        let actors = ow_world::actors::actors_of(vm)?;
        let guard = actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?;
        let list = guard.list();
        let generation = guard.list_generation();
        let list_len = list.len();
        let list_tail = list.last().copied();
        let pawn_class = vm.space.classes.by_path(PAWN_CLASS);
        let pickup_class = vm.space.classes.by_path(WILLOW_PICKUP_CLASS);
        {
            let cache = self.actor_cache.borrow();
            if cache.valid
                && cache.generation == generation
                && cache.list_len == list_len
                && cache.list_tail == list_tail
                && cache.pawn_class == pawn_class
                && cache.pickup_class == pickup_class
            {
                return Ok(());
            }
        }
        let mut cache = self.actor_cache.borrow_mut();
        cache.cached_triggers.clear();
        cache.cached_pawns.clear();
        cache.cached_pickups.clear();
        cache.cached_snapshot_actors.clear();
        for &o in list {
            let Ok(obj) = vm.space.heap.get(o) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            if let Some(layout) = vm.space.classes.get_layout(obj.class)
                && layout.path().as_str().contains("Trigger")
            {
                cache.cached_triggers.push(o);
            }
            let is_pawn = pawn_class.is_some_and(|c| vm.space.classes.is_child_of(obj.class, c));
            if is_pawn {
                cache.cached_pawns.push(o);
                cache.cached_snapshot_actors.push((o, false));
            } else if pickup_class.is_some_and(|c| vm.space.classes.is_child_of(obj.class, c)) {
                cache.cached_pickups.push(o);
                cache.cached_snapshot_actors.push((o, true));
            }
        }
        cache.valid = true;
        cache.generation = generation;
        cache.list_len = list_len;
        cache.list_tail = list_tail;
        cache.pawn_class = pawn_class;
        cache.pickup_class = pickup_class;
        Ok(())
    }

    /// Detects player capsule overlap with live VM `Trigger` / `TriggerVolume` actors and fires
    /// `Engine.SeqEvent_Touch` / `SeqEvent_UnTouch` edges on `KismetRuntime` (Wave G2-1; **UNVERIFIED**).
    fn sync_kismet_trigger_touches(&mut self, player_loc: V3, instigator: Option<ObjRef>) {
        if self.refresh_actor_cache().is_err() {
            return;
        }
        let mut currently_touching = DetSet::new();
        {
            let cache = self.actor_cache.borrow();
            let space = &self.world.vm.space;
            for &o in &cache.cached_triggers {
                if Some(o) == instigator {
                    continue;
                }
                let Ok(obj) = space.heap.get(o) else {
                    continue;
                };
                if obj.destroyed {
                    continue;
                }
                let Some((_, loc_val)) = read_scalar_prop(space, o, "Location") else {
                    continue;
                };
                let Some(loc_f32) = vector_of(space, &loc_val) else {
                    continue;
                };
                let (mut rad, mut hh) = (128.0f64, 128.0f64);
                if let Some(cyl) = read_scalar_object(space, o, "CylinderComponent") {
                    if let Some(r) = read_finite_float(space, cyl, "CollisionRadius")
                        && r > 0.0
                    {
                        rad = f64::from(r);
                    }
                    if let Some(h) = read_finite_float(space, cyl, "CollisionHeight")
                        && h > 0.0
                    {
                        hh = f64::from(h);
                    }
                }
                let dx = player_loc[0] - f64::from(loc_f32[0]);
                let dy = player_loc[1] - f64::from(loc_f32[1]);
                let dz = (player_loc[2] - f64::from(loc_f32[2])).abs();
                let eff_r = rad + 34.0;
                if dx * dx + dy * dy <= eff_r * eff_r && dz <= hh + 78.0 {
                    currently_touching.insert(o);
                }
            }
        }
        let entered: Vec<ObjRef> = currently_touching
            .iter()
            .copied()
            .filter(|o| !self.touched_trigger_actors.contains(o))
            .collect();
        let exited: Vec<ObjRef> = self
            .touched_trigger_actors
            .iter()
            .copied()
            .filter(|o| !currently_touching.contains(o))
            .collect();
        self.touched_trigger_actors = currently_touching;
        for o in entered {
            let _ = crate::world::fire_touch_event(&mut self.world.vm, o, instigator);
        }
        for o in exited {
            let _ = crate::world::fire_untouch_event(&mut self.world.vm, o, instigator);
        }
    }

    /// Returns `true` when `self.world` is not halted and has an installed VM `KismetRuntime`
    /// with indexed sequences/ops or registered `GameSequences` (`Phase 4A`; **UNVERIFIED**).
    pub fn is_kismet_runtime_active(&self) -> bool {
        if self.world_frame.halted.is_some() {
            return false;
        }
        let Some(rt) = crate::world::kismet_runtime::kismet_runtime_of(&self.world.vm) else {
            return false;
        };
        if let Ok(guard) = rt.try_borrow() {
            let diag = guard.diagnostics();
            if diag.sequences_indexed > 0 || diag.ops_indexed > 0 {
                return true;
            }
        }
        self.world
            .vm
            .service::<ow_world::world::GameSequences>()
            .and_then(|s| s.try_borrow().ok().map(|g| !g.list().is_empty()))
            .unwrap_or(false)
    }

    pub fn initial_state(&mut self) -> InitialGameplayState {
        let (_, pawn) = self.resolve_player_handles();
        let (pawn_snapshots, _) = match self.read_back_world_frame_and_snapshots(pawn) {
            Ok(res) => res,
            Err(_) => self.collect_pawn_snapshots_and_health(pawn),
        };
        let hud = self.build_hud_snapshot(None);
        let ui = (self.ui.player().movie_count() > 0).then(|| self.ui.snapshot());
        let kismet_active = self.is_kismet_runtime_active();
        let active_missions = self
            .mission_bridge
            .try_borrow()
            .map(|b| b.active_mission_snapshots())
            .unwrap_or_default();
        InitialGameplayState {
            frame: self.world_frame.clone(),
            pawn_snapshots,
            down_constraints: self.down.constraints(),
            hud,
            ui,
            kismet_active,
            active_missions,
        }
    }

    fn resolve_object_by_path(&mut self, raw_path: &str) -> Result<ObjRef, String> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err("object path must not be empty".to_string());
        }
        if let Ok(path) = ObjectPath::parse(trimmed) {
            let found = self.world.vm.defs.find(&mut self.world.vm.space, &path);
            self.world.vm.log.extend(self.world.vm.defs.take_log());
            match found {
                Ok(Some(obj)) => {
                    let loaded = self.world.vm.defs.ensure_loaded(&mut self.world.vm.space, obj);
                    self.world.vm.log.extend(self.world.vm.defs.take_log());
                    loaded.map_err(|e| e.to_string())?;
                    return Ok(obj);
                }
                Ok(None) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        self.resolve_actor_by_path_or_leaf(trimmed)
            .ok_or_else(|| format!("object not found: {trimmed}"))
    }

    fn execute_step_command(
        &mut self,
        step: u64,
        cmd: GameplayStepCmd,
        instigator: Option<ObjRef>,
        diagnostics: &mut Vec<GameplayStop>,
    ) {
        match cmd {
            GameplayStepCmd::SetCollisionSourceEnabled { source, enabled } => {
                self.collision.set_source_enabled(source, enabled);
                if let Some(provider) = &self.level_collision_provider {
                    provider.set_source_enabled(source, enabled);
                }
            }
            GameplayStepCmd::SetDynamicBlockingVolumeEnabled { actor_path, enabled } => {
                if let Some(provider) = &self.level_collision_provider {
                    let _ = provider.set_dynamic_blocking_volume_enabled(&actor_path, enabled);
                }
            }
            GameplayStepCmd::StartMission { mission_key } => {
                let res = match self.mission_bridge.try_borrow_mut() {
                    Ok(mut bridge) => bridge.start_mission(&mut self.world.vm, &mission_key),
                    Err(_) => Err("WorldMissionBridge is currently borrowed".to_string()),
                };
                if let Err(msg) = res {
                    diagnostics.push(GameplayStop {
                        step,
                        subsystem: "mission_bridge".into(),
                        not_yet: false,
                        partial_writes: false,
                        message: msg,
                    });
                }
            }
            GameplayStepCmd::UpdateMissionObjective {
                mission_key,
                objective_name,
                bit,
            } => {
                let res = match self.mission_bridge.try_borrow_mut() {
                    Ok(mut bridge) => {
                        bridge.update_objective(&mut self.world.vm, &mission_key, &objective_name, bit)
                    }
                    Err(_) => Err("WorldMissionBridge is currently borrowed".to_string()),
                };
                if let Err(msg) = res {
                    diagnostics.push(GameplayStop {
                        step,
                        subsystem: "mission_bridge".into(),
                        not_yet: false,
                        partial_writes: false,
                        message: msg,
                    });
                }
            }
            GameplayStepCmd::CompleteMission { mission_key } => {
                let res = match self.mission_bridge.try_borrow_mut() {
                    Ok(mut bridge) => bridge.complete_mission(&mut self.world.vm, &mission_key),
                    Err(_) => Err("WorldMissionBridge is currently borrowed".to_string()),
                };
                if let Err(msg) = res {
                    diagnostics.push(GameplayStop {
                        step,
                        subsystem: "mission_bridge".into(),
                        not_yet: false,
                        partial_writes: false,
                        message: msg,
                    });
                }
            }
            GameplayStepCmd::EvaluateInteractiveUse {
                actor_path,
                provider_path,
            } => {
                let already_cached = provider_path.is_none()
                    && self
                        .mission_bridge
                        .try_borrow()
                        .ok()
                        .is_some_and(|b| b.has_behavior_provider(&actor_path));
                let res = if already_cached {
                    match self.mission_bridge.try_borrow_mut() {
                        Ok(mut bridge) => bridge.evaluate_registered_interactive_use(
                            &mut self.world.vm,
                            &actor_path,
                            instigator,
                        ),
                        Err(_) => Err("WorldMissionBridge is currently borrowed".to_string()),
                    }
                } else {
                    let resolved_provider = match provider_path.as_deref() {
                        Some(path) => self.resolve_object_by_path(path),
                        None => self
                            .resolve_actor_by_path_or_leaf(&actor_path)
                            .ok_or_else(|| format!("interactive actor not found: {actor_path}"))
                            .and_then(|actor_obj| {
                                let p_obj = read_scalar_object(
                                    &self.world.vm.space,
                                    actor_obj,
                                    "BehaviorProvider",
                                )
                                .or_else(|| {
                                    read_scalar_object(
                                        &self.world.vm.space,
                                        actor_obj,
                                        "BehaviorProviderDefinition",
                                    )
                                })
                                .ok_or_else(|| {
                                    format!("interactive actor {actor_path} has no BehaviorProvider")
                                })?;
                                let loaded = self
                                    .world
                                    .vm
                                    .defs
                                    .ensure_loaded(&mut self.world.vm.space, p_obj);
                                self.world.vm.log.extend(self.world.vm.defs.take_log());
                                loaded.map_err(|e| e.to_string())?;
                                Ok(p_obj)
                            }),
                    };
                    match resolved_provider {
                        Ok(provider_def) => match self.mission_bridge.try_borrow_mut() {
                            Ok(mut bridge) => bridge.evaluate_interactive_use(
                                &mut self.world.vm,
                                &actor_path,
                                provider_def,
                                instigator,
                            ),
                            Err(_) => Err("WorldMissionBridge is currently borrowed".to_string()),
                        },
                        Err(msg) => Err(msg),
                    }
                };
                if let Err(msg) = res {
                    diagnostics.push(GameplayStop {
                        step,
                        subsystem: "mission_bridge".into(),
                        not_yet: false,
                        partial_writes: false,
                        message: msg,
                    });
                }
            }
            GameplayStepCmd::FireBehaviorEvent {
                actor_path,
                event_name,
            } => {
                let res = match self.mission_bridge.try_borrow_mut() {
                    Ok(mut bridge) => {
                        bridge.fire_behavior_event(&mut self.world.vm, &actor_path, &event_name, &[])
                    }
                    Err(_) => Err("WorldMissionBridge is currently borrowed".to_string()),
                };
                if let Err(msg) = res {
                    diagnostics.push(GameplayStop {
                        step,
                        subsystem: "mission_bridge".into(),
                        not_yet: false,
                        partial_writes: false,
                        message: msg,
                    });
                }
            }
            GameplayStepCmd::SetGoldenKeys { count } => {
                let _ = sync_golden_key_balance(&self.world.vm, count);
            }
        }
    }

    fn forward_bridge_remote_events_to_kismet(
        &mut self,
        events_pushed_before: u64,
        effects_pushed_before: u64,
        instigator: Option<ObjRef>,
    ) {
        let Some(rt) = crate::world::kismet_runtime::kismet_runtime_of(&self.world.vm) else {
            return;
        };
        let (mission_remotes, kismet_remotes): (Vec<(String, String)>, Vec<String>) =
            match self.mission_bridge.try_borrow() {
                Ok(bridge) => {
                    let new_events = (bridge
                        .events_pushed_total()
                        .saturating_sub(events_pushed_before) as usize)
                        .min(bridge.pending_events().len());
                    let events_start = bridge.pending_events().len().saturating_sub(new_events);
                    let m = bridge
                        .pending_events()
                        .iter()
                        .skip(events_start)
                        .filter_map(|ev| match ev {
                            MissionBridgeEvent::RemoteEvent {
                                mission_path,
                                event_name,
                            } => Some((mission_path.clone(), event_name.clone())),
                            _ => None,
                        })
                        .collect();
                    let new_effects = (bridge
                        .effects_pushed_total()
                        .saturating_sub(effects_pushed_before) as usize)
                        .min(bridge.pending_effects().len());
                    let effects_start = bridge.pending_effects().len().saturating_sub(new_effects);
                    let k = bridge
                        .pending_effects()
                        .iter()
                        .skip(effects_start)
                        .filter_map(|eff| match eff {
                            BehaviorDispatchEffect::KismetRemoteEvent { event_name, .. } => {
                                Some(event_name.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    (m, k)
                }
                Err(_) => return,
            };
        if let Ok(mut guard) = rt.try_borrow_mut() {
            for (mission_path, event_name) in mission_remotes {
                let _ = guard.fire_mission_remote_event(
                    &mut self.world.vm,
                    Some(&mission_path),
                    &event_name,
                    instigator,
                );
                let _ = guard.fire_remote_event(&mut self.world.vm, &event_name, instigator);
            }
            for event_name in kismet_remotes {
                let _ = guard.fire_remote_event(&mut self.world.vm, &event_name, instigator);
            }
        }
    }

    fn resolve_player_handles(&self) -> (Option<ObjRef>, Option<ObjRef>) {
        let vm = &self.world.vm;
        let is_live = |o: ObjRef| vm.space.heap.get(o).is_ok_and(|obj| !obj.destroyed);
        let ctrl = self.player_controller_override.filter(|&o| is_live(o)).or_else(|| {
            let actors = ow_world::actors::actors_of(vm).ok()?;
            let guard = actors.try_borrow().ok()?;
            guard.local_players().iter().copied().find(|&c| is_live(c))
        });
        let pawn = self.player_pawn_override.filter(|&o| is_live(o)).or_else(|| {
            let c = ctrl?;
            read_scalar_object(&vm.space, c, "Pawn").filter(|&p| is_live(p))
        });
        (ctrl, pawn)
    }

    fn read_back_world_frame(&mut self) -> Result<(), VmError> {
        let wi = self
            .world
            .actors()
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info();
        let (t, d) = match wi {
            Some(wi) => (
                read_finite_float(&self.world.vm.space, wi, "TimeSeconds"),
                read_finite_float(&self.world.vm.space, wi, "DeltaSeconds"),
            ),
            None => (None, None),
        };
        self.refresh_actor_cache()?;
        let (pawns, unplaced) = {
            let cache = self.actor_cache.borrow();
            let vm = &self.world.vm;
            let mut out = Vec::with_capacity(cache.cached_pawns.len());
            let mut unplaced = Vec::new();
            for &o in &cache.cached_pawns {
                let object = vm.space.heap.get(o)?;
                if object.destroyed {
                    continue;
                }
                match pawn_actor_of(vm, o)? {
                    Ok(p) => out.push(p),
                    Err(why) => unplaced.push(why),
                }
            }
            (out, unplaced)
        };
        let player = read_player(&self.world.vm)?;
        self.world_frame.time_seconds = t;
        self.world_frame.delta_seconds = d;
        self.world_frame.pawns = pawns;
        self.world_frame.unplaced = unplaced;
        self.world_frame.player = player;
        Ok(())
    }

    /// Fused world-frame + pawn-snapshot + health readback: computes `pawn_actor_of` ONCE per cached pawn
    /// (plus cached pickups) instead of scanning all map actors twice per tick.
    fn read_back_world_frame_and_snapshots(
        &mut self,
        player_pawn: Option<ObjRef>,
    ) -> Result<(Vec<WorldPawnSnapshot>, Vec<(String, f32, f32)>), VmError> {
        let wi = self
            .world
            .actors()
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info();
        let (t, d) = match wi {
            Some(wi) => (
                read_finite_float(&self.world.vm.space, wi, "TimeSeconds"),
                read_finite_float(&self.world.vm.space, wi, "DeltaSeconds"),
            ),
            None => (None, None),
        };
        self.refresh_actor_cache()?;
        let (pawns, unplaced, snapshots, health_out) = {
            let cache = self.actor_cache.borrow();
            let vm = &self.world.vm;
            let mut pawns = Vec::with_capacity(cache.cached_pawns.len());
            let mut unplaced = Vec::new();
            let mut out = Vec::with_capacity(cache.cached_snapshot_actors.len());
            let mut health_out = Vec::new();

            for &(o, is_pickup) in &cache.cached_snapshot_actors {
                let Ok(obj) = vm.space.heap.get(o) else {
                    continue;
                };
                if obj.destroyed {
                    continue;
                }
                if is_pickup {
                    let Ok(Ok(actor)) = pawn_actor_of(vm, o) else {
                        continue;
                    };
                    if read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false)
                        || read_scalar_bool(&vm.space, o, "bPickupable") == Some(false)
                    {
                        continue;
                    }
                    let snap = WorldPawnSnapshot::from_actor(actor)
                        .with_role(PawnRole::LootMarker)
                        .with_pose_state(PawnPoseState::Alive);
                    out.push(snap);
                    continue;
                }

                let actor = match pawn_actor_of(vm, o)? {
                    Ok(a) => a,
                    Err(why) => {
                        unplaced.push(why);
                        continue;
                    }
                };
                pawns.push(actor.clone());

                let pool_hp = read_pawn_health_pool(&vm.space, o);
                let is_dead = read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false)
                    || read_scalar_bool(&vm.space, o, "bIsDead").unwrap_or(false)
                    || pool_hp.is_some_and(|(hp, _)| hp <= 0.0);
                let is_injured = read_scalar_bool(&vm.space, o, "bIsInjured").unwrap_or(false);
                let pose_state = if is_dead {
                    PawnPoseState::Dead
                } else if is_injured {
                    PawnPoseState::Downed
                } else {
                    PawnPoseState::Alive
                };
                let role = if pose_state == PawnPoseState::Downed {
                    PawnRole::Downed
                } else if Some(o) == player_pawn {
                    PawnRole::Pawn
                } else {
                    let classified = PawnRole::classify(&actor.class, actor.archetype.as_deref());
                    if classified == PawnRole::Enemy
                        && !is_hostile_pawn_to_player(vm, player_pawn, o, &actor)
                    {
                        PawnRole::Pawn
                    } else {
                        classified
                    }
                };
                if Some(o) != player_pawn
                    && let Some((cur, max)) = pool_hp
                {
                    let reported_cur = if is_dead { 0.0 } else { cur.max(0.0) };
                    health_out.push((actor.path.clone(), reported_cur, max));
                }
                let mut snap = WorldPawnSnapshot::from_actor(actor)
                    .with_role(role)
                    .with_pose_state(pose_state);
                if Some(o) == player_pawn {
                    snap = snap.with_visible(false);
                }
                out.push(snap);
            }
            (pawns, unplaced, out, health_out)
        };
        let player = read_player(&self.world.vm)?;
        self.world_frame.time_seconds = t;
        self.world_frame.delta_seconds = d;
        self.world_frame.pawns = pawns;
        self.world_frame.unplaced = unplaced;
        self.world_frame.player = player;
        Ok((snapshots, health_out))
    }

    /// Collects rich [`WorldPawnSnapshot`]s (pawns with Alive/Downed/Dead pose state + live `WillowPickup`
    /// loot markers) together with `(actor.path, current_health, max_health)` read from VM pawn `HealthPool`s
    /// for `PawnLayer::sync_snapshots` and `PlayWorld`'s `HostTargetRegistry`.
    fn collect_pawn_snapshots_and_health(
        &self,
        player_pawn: Option<ObjRef>,
    ) -> (Vec<WorldPawnSnapshot>, Vec<(String, f32, f32)>) {
        if self.refresh_actor_cache().is_err() {
            return (Vec::new(), Vec::new());
        }
        let vm = &self.world.vm;
        let cache = self.actor_cache.borrow();
        let mut out = Vec::with_capacity(cache.cached_snapshot_actors.len());
        let mut health_out = Vec::new();

        for &(o, is_pickup) in &cache.cached_snapshot_actors {
            let Ok(obj) = vm.space.heap.get(o) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            let Ok(Ok(actor)) = pawn_actor_of(vm, o) else {
                continue;
            };
            if is_pickup {
                // Skip disabled/consumed pickups (bPickupable == false or bDeleteMe == true).
                if read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false)
                    || read_scalar_bool(&vm.space, o, "bPickupable") == Some(false)
                {
                    continue;
                }
                let snap = WorldPawnSnapshot::from_actor(actor)
                    .with_role(PawnRole::LootMarker)
                    .with_pose_state(PawnPoseState::Alive);
                out.push(snap);
                continue;
            }

            let pool_hp = read_pawn_health_pool(&vm.space, o);
            let is_dead = read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false)
                || read_scalar_bool(&vm.space, o, "bIsDead").unwrap_or(false)
                || pool_hp.is_some_and(|(hp, _)| hp <= 0.0);
            let is_injured = read_scalar_bool(&vm.space, o, "bIsInjured").unwrap_or(false);
            let pose_state = if is_dead {
                PawnPoseState::Dead
            } else if is_injured {
                PawnPoseState::Downed
            } else {
                PawnPoseState::Alive
            };
            let role = if pose_state == PawnPoseState::Downed {
                PawnRole::Downed
            } else if Some(o) == player_pawn {
                PawnRole::Pawn
            } else {
                let classified = PawnRole::classify(&actor.class, actor.archetype.as_deref());
                if classified == PawnRole::Enemy && !is_hostile_pawn_to_player(vm, player_pawn, o, &actor) {
                    PawnRole::Pawn
                } else {
                    classified
                }
            };
            if Some(o) != player_pawn
                && let Some((cur, max)) = pool_hp
            {
                let reported_cur = if is_dead { 0.0 } else { cur.max(0.0) };
                health_out.push((actor.path.clone(), reported_cur, max));
            }
            let mut snap = WorldPawnSnapshot::from_actor(actor)
                .with_role(role)
                .with_pose_state(pose_state);
            // Hide the local player's own third-person body in first-person view so it never blocks the camera.
            if Some(o) == player_pawn {
                snap = snap.with_visible(false);
            }
            out.push(snap);
        }
        (out, health_out)
    }

    /// Collects rich [`WorldPawnSnapshot`]s (pawns with Alive/Downed/Dead pose state + live `WillowPickup`
    /// loot markers) for `PawnLayer::sync_snapshots`.
    fn collect_pawn_snapshots(&self, player_pawn: Option<ObjRef>) -> Vec<WorldPawnSnapshot> {
        self.collect_pawn_snapshots_and_health(player_pawn).0
    }

    /// Looks up a live non-player VM pawn by its `WorldPawnSnapshot.actor.path`, skipping destroyed, deleting,
    /// or dead pawns so corpses never absorb bridged projectile/splash/DOT damage (lane A1/A3).
    fn find_live_pawn_by_path(&self, target_path: &str, exclude: Option<ObjRef>) -> Option<(ObjRef, V3)> {
        self.refresh_actor_cache().ok()?;
        let vm = &self.world.vm;
        let cache = self.actor_cache.borrow();
        for &o in &cache.cached_pawns {
            if Some(o) == exclude {
                continue;
            }
            let Ok(obj) = vm.space.heap.get(o) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            if read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false)
                || read_scalar_bool(&vm.space, o, "bIsDead").unwrap_or(false)
                || read_pawn_health_value(&vm.space, o).is_some_and(|hp| hp <= 0.0)
            {
                continue;
            }
            let Ok(Ok(actor)) = pawn_actor_of(vm, o) else {
                continue;
            };
            if !actor.path.eq_ignore_ascii_case(target_path) {
                continue;
            }
            if !is_hostile_pawn_to_player(vm, exclude, o, &actor) {
                continue;
            }
            let loc = [
                f64::from(actor.location[0]),
                f64::from(actor.location[1]),
                f64::from(actor.location[2]),
            ];
            return Some((o, loc));
        }
        None
    }

    fn collect_live_pickups(&self) -> Vec<ObjRef> {
        if self.refresh_actor_cache().is_err() {
            return Vec::new();
        }
        let vm = &self.world.vm;
        let cache = self.actor_cache.borrow();
        let mut out = Vec::with_capacity(cache.cached_pickups.len());
        for &o in &cache.cached_pickups {
            let Ok(obj) = vm.space.heap.get(o) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            if read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false) {
                continue;
            }
            out.push(o);
        }
        out
    }

    /// Collects shootable live world pawn targets per-pawn so dead/deleting pawns never absorb shots and a single
    /// non-resident/unloaded pawn logs a diagnostic without disabling hits against all live enemies (lane H-PLAY-SYNC).
    fn collect_live_combat_targets(
        &self,
        step: u64,
        exclude: Option<ObjRef>,
        diagnostics: &mut Vec<GameplayStop>,
    ) -> Vec<PawnTarget> {
        const WHAT: &str = "collect_live_combat_targets";
        let vm = &self.world.vm;
        if let Err(e) = self.refresh_actor_cache() {
            if !matches!(e, VmError::ServiceBorrowed(_)) {
                diagnostics.push(vm_stop(step, "weapon_targets", &e));
            }
            return Vec::new();
        }
        let Shape::Cylinder { radius: fallback_r, half_height: fallback_h } = FALLBACK_ENEMY_SHAPE else {
            return Vec::new();
        };

        let cache = self.actor_cache.borrow();
        let mut out = Vec::with_capacity(cache.cached_pawns.len());
        for &o in &cache.cached_pawns {
            if Some(o) == exclude {
                continue;
            }
            let Ok(obj) = vm.space.heap.get(o) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            if let Err(e) = check_resident_read_only(vm, o, WHAT) {
                diagnostics.push(vm_stop(step, "weapon_targets", &e));
                continue;
            }
            // Skip dead or deleting pawns so corpses do not absorb shots or shield live enemies behind them.
            if read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false)
                || read_scalar_bool(&vm.space, o, "bIsDead").unwrap_or(false)
                || read_pawn_health_value(&vm.space, o).is_some_and(|hp| hp <= 0.0)
            {
                continue;
            }
            let Some((p_loc, loc_val)) = read_scalar_prop(&vm.space, o, "Location") else {
                continue;
            };
            if vm.defs.is_skipped_or_inherited(&vm.space, o, p_loc) {
                let err: VmError = NotYet::not_read(
                    format!("{WHAT}: {}.Location was skipped when decoded", object_label(vm, o)),
                    RECORD,
                )
                .into();
                diagnostics.push(vm_stop(step, "weapon_targets", &err));
                continue;
            }
            let Some(loc_f32) = vector_of(&vm.space, &loc_val) else {
                continue;
            };
            let loc = [f64::from(loc_f32[0]), f64::from(loc_f32[1]), f64::from(loc_f32[2])];

            let mut dims: Option<(f64, f64)> = None;
            if let Some(cyl) = read_scalar_object(&vm.space, o, "CylinderComponent") {
                match check_resident_read_only(vm, cyl, WHAT) {
                    Ok(()) => {
                        if let (Some(r), Some(h)) = (
                            read_finite_float(&vm.space, cyl, "CollisionRadius"),
                            read_finite_float(&vm.space, cyl, "CollisionHeight"),
                        ) && r > 0.0
                            && h > 0.0
                        {
                            dims = Some((f64::from(r), f64::from(h)));
                        }
                    }
                    Err(e) => diagnostics.push(vm_stop(step, "weapon_targets", &e)),
                }
            }
            let (radius, half_height) = dims.unwrap_or((fallback_r, fallback_h));
            out.push(PawnTarget::cylinder(o, loc, radius, half_height));
        }
        out
    }

    fn collect_phaselock_candidates(&self, exclude: Option<ObjRef>) -> Vec<PhaselockCandidate> {
        if self.refresh_actor_cache().is_err() {
            return Vec::new();
        }
        let vm = &self.world.vm;
        let cache = self.actor_cache.borrow();
        let mut out = Vec::with_capacity(cache.cached_pawns.len());
        for &o in &cache.cached_pawns {
            if Some(o) == exclude {
                continue;
            }
            let Ok(obj) = vm.space.heap.get(o) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            if read_scalar_bool(&vm.space, o, "bDeleteMe").unwrap_or(false)
                || read_scalar_bool(&vm.space, o, "bIsDead").unwrap_or(false)
                || read_pawn_health_value(&vm.space, o).is_some_and(|hp| hp <= 0.0)
            {
                continue;
            }
            let Ok(Ok(actor)) = pawn_actor_of(vm, o) else {
                continue;
            };
            if !is_hostile_pawn_to_player(vm, exclude, o, &actor) {
                continue;
            }
            let mut radius = 42.0f64;
            if let Some(cyl) = read_scalar_object(&vm.space, o, "CylinderComponent")
                && let Some(r) = read_finite_float(&vm.space, cyl, "CollisionRadius")
                && r > 0.0
            {
                radius = f64::from(r);
            }
            out.push(PhaselockCandidate::new(
                o,
                radius,
                f64::from(crate::loadout::PHASELOCK_CHEST_AIM_Z_OFFSET_UU),
            ));
        }
        out
    }

    fn build_hud_snapshot(&self, target_prompt: Option<String>) -> HudSnapshot {
        let ds = self.down.state();
        let (ctrl, pawn) = self.resolve_player_handles();
        let initial_obs = if ds.health.is_none() {
            pawn.and_then(|p| self.down.observe(&self.world, p).ok())
        } else {
            None
        };
        let vitals = initial_obs.as_ref().unwrap_or(ds);
        let exp_level = if self.world.vm.parity == ParityMode::Off {
            read_player_exp_level(&self.world.vm.space, ctrl, pawn)
        } else {
            None
        };
        let ammo = self.gun.ammo();
        HudSnapshot {
            health: vitals.health,
            max_health: vitals.max_health,
            shield: vitals.shield,
            max_shield: vitals.max_shield,
            exp_level,
            ammo_in_clip: ammo.map(|a| a.in_clip),
            ammo_clip_size: ammo.map(|a| a.clip_size),
            ammo_total: ammo.and_then(|a| a.total_ammo),
            reloading: self.gun.is_reloading(),
            down_phase: vitals.phase,
            bleedout_remaining: vitals.bleedout_remaining(),
            target_prompt,
            interact_status: self.last_interact_status.clone(),
            mission_status: self.last_mission_status.clone(),
            phaselock: self.last_phaselock.clone(),
            active_arms_action: self.last_arms_action,
            world_ticks: self.world_frame.ticks,
            world_halted: self.world_frame.halted.as_ref().map(|h| h.message.clone()),
            ..HudSnapshot::default()
        }
    }

    fn step_inner(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
        let mut diagnostics = std::mem::take(&mut self.startup_diagnostics);

        // Write-free preflight: parity mode and finite request inputs.
        if self.world.vm.parity != ParityMode::Off {
            let ny = NotYet::not_read(
                "GameplayWorld::step_gameplay requires ParityMode::Off (Reference unchanged)",
                RECORD,
            );
            diagnostics.push(GameplayStop {
                step: req.step,
                subsystem: "preflight".into(),
                not_yet: true,
                partial_writes: false,
                message: ny.to_string(),
            });
            return GameplayStepReply {
                world_frame: self.world_frame.clone(),
                down_state: self.down.state().clone(),
                down_constraints: self.down.constraints(),
                hud: self.build_hud_snapshot(None),
                diagnostics,
                ..GameplayStepReply::default()
            };
        }
        if !req.dt.is_finite()
            || req.dt < 0.0
            || !is_finite(req.mover_location)
            || !is_finite(req.mover_velocity)
            || !is_finite(req.eye)
            || !req.mover_location.iter().all(|&c| (c as f32).is_finite())
            || !req.mover_velocity.iter().all(|&c| (c as f32).is_finite())
            || !req.eye.iter().all(|&c| (c as f32).is_finite())
            || req.host_projectile_hits.iter().any(|h| {
                h.target_path.trim().is_empty()
                    || !h.damage.is_finite()
                    || h.damage < 0.0
                    || !(h.damage as f32).is_finite()
            })
        {
            diagnostics.push(GameplayStop {
                step: req.step,
                subsystem: "preflight".into(),
                not_yet: false,
                partial_writes: false,
                message: "non-finite or negative gameplay step request input".into(),
            });
            return GameplayStepReply {
                world_frame: self.world_frame.clone(),
                down_state: self.down.state().clone(),
                down_constraints: self.down.constraints(),
                hud: self.build_hud_snapshot(None),
                diagnostics,
                ..GameplayStepReply::default()
            };
        }

        // 0. Propagate dynamic host collision-source toggles (e.g. opened/closed doors, lane I1) into both the
        // host `CollisionWorld` and the shared `LevelCollisionProvider` BEFORE weapon traces, physics, interact
        // probes, and AI senses run.
        for &(source, enabled) in &req.collision_toggles {
            self.collision.set_source_enabled(source, enabled);
            if let Some(provider) = &self.level_collision_provider {
                provider.set_source_enabled(source, enabled);
            }
        }

        let (player_ctrl, player_pawn) = self.resolve_player_handles();
        let cmd_instigator = player_pawn.or(player_ctrl);

        // 0b. Execute queued structured commands (collision toggles, cooked mission lifecycle,
        // interactive BehaviorProviderDefinition evaluation) BEFORE `world.tick` so updated collision and
        // mission/behavior remote events take effect on the same tick (Wave A3; UNVERIFIED).
        let (events_pushed_before, effects_pushed_before) = self
            .mission_bridge
            .try_borrow()
            .map(|b| (b.events_pushed_total(), b.effects_pushed_total()))
            .unwrap_or((0, 0));
        let cmds: Vec<GameplayStepCmd> = self.pending_commands.drain(..).collect();
        if !cmds.is_empty() {
            for cmd in cmds {
                self.execute_step_command(req.step, cmd, cmd_instigator, &mut diagnostics);
            }
            self.forward_bridge_remote_events_to_kismet(
                events_pushed_before,
                effects_pushed_before,
                cmd_instigator,
            );
        }

        // 1. Push H4 Mover pose (Location, Rotation, Velocity) -> world Maya player pawn BEFORE world/AI/combat/interact/down.
        let mut pushed_loc: Option<[f32; 3]> = None;
        if !req.fly_active
            && let Some(pawn) = player_pawn
        {
            let loc = [
                req.mover_location[0] as f32,
                req.mover_location[1] as f32,
                req.mover_location[2] as f32,
            ];
            let vel = [
                req.mover_velocity[0] as f32,
                req.mover_velocity[1] as f32,
                req.mover_velocity[2] as f32,
            ];
            let rot = Rotator::new(
                req.mover_rotation.pitch,
                normalize_axis(req.mover_rotation.yaw),
                req.mover_rotation.roll,
            );
            match push_mover_pose(&mut self.world.vm, pawn, player_ctrl, loc, rot, vel) {
                Ok(()) => pushed_loc = Some(loc),
                Err(e) => diagnostics.push(vm_stop(req.step, "player_pose_push", &e)),
            }
            if !self.ai.senses().borrow().registered_actors().contains(&pawn) {
                let _ = self.ai.register_player(pawn, Some(self.down.config().standing_eye_height));
            }
        }

        // 1b. Dispatch proximity Kismet `SeqEvent_Touch` / `SeqEvent_UnTouch` BEFORE `world.tick`
        // so sequences react on the same tick (Wave G2-1; UNVERIFIED).
        let kismet_instigator = player_pawn.or(player_ctrl);
        if !req.fly_active {
            self.sync_kismet_trigger_touches(req.mover_location, kismet_instigator);
        }

        // 2. Step ow_world::World::tick (terminal on halt, matching world.rs semantics).
        if self.world_frame.halted.is_none() && req.dt > 0.0 {
            let tick = self.world_frame.ticks + 1;
            let clock_before = self.world.vm.clock.tick();
            match self.world.tick(req.dt) {
                Ok(_) => self.world_frame.ticks = tick,
                Err(e) => {
                    let not_yet = matches!(e, WorldError::Vm(VmError::NotYet(_)));
                    let partial_writes = self.world.vm.clock.tick() != clock_before;
                    let msg = e.to_string();
                    self.world_frame.halted = Some(Halt {
                        tick,
                        message: msg.clone(),
                        not_yet,
                        partial_writes,
                    });
                    diagnostics.push(GameplayStop {
                        step: req.step,
                        subsystem: "world_tick".into(),
                        not_yet,
                        partial_writes,
                        message: msg,
                    });
                }
            }
        }

        // 2b. Tick `WorldMissionBridge` (active cooked missions + cached interactive behavior providers;
        // Wave A3, UNVERIFIED) and forward any tick-emitted remote events into `KismetRuntime`.
        if self.world_frame.halted.is_none() && req.dt > 0.0 {
            let (tick_events_before, tick_effects_before) = self
                .mission_bridge
                .try_borrow()
                .map(|b| (b.events_pushed_total(), b.effects_pushed_total()))
                .unwrap_or((0, 0));
            let tick_res = match self.mission_bridge.try_borrow_mut() {
                Ok(mut bridge) => bridge.tick(&mut self.world.vm, req.dt),
                Err(_) => Err("WorldMissionBridge is currently borrowed".to_string()),
            };
            if let Err(msg) = tick_res {
                diagnostics.push(GameplayStop {
                    step: req.step,
                    subsystem: "mission_bridge".into(),
                    not_yet: false,
                    partial_writes: false,
                    message: msg,
                });
            }
            self.forward_bridge_remote_events_to_kismet(
                tick_events_before,
                tick_effects_before,
                cmd_instigator,
            );
        }

        // 3. Step HostAiRuntime (senses + minds + waypoint locomotion).
        if req.dt > 0.0 {
            if let Err(e) = self.ai.sync_destroyed(&self.world.vm) {
                diagnostics.push(vm_stop(req.step, "ai_sync", &e));
            }
            let has_minds = !self.ai.minds().is_empty();
            let has_followers = !self.ai.follower().registered_pawns().is_empty();
            if has_minds || has_followers {
                match self.ai_globals {
                    Some(globals) => {
                        if let Err(e) = self.ai.step(&mut self.world.vm, globals, req.dt) {
                            diagnostics.push(vm_stop(req.step, "ai_step", &e));
                        }
                    }
                    None if has_followers => {
                        if let Err(e) = self.ai.step_locomotion(&mut self.world.vm, f64::from(req.dt)) {
                            diagnostics.push(vm_stop(req.step, "ai_locomotion", &e));
                        }
                    }
                    None => {}
                }
            }
        }

        // 4. Weapon combat: optional loadout slot swap -> resolve equipped weapon -> reload -> Gun::step_combat -> dispatch_combat_shot.
        let mut arms_trigger: Option<ArmsAction> = None;
        if let Some(new_gun) = &req.swap_gun {
            self.gun = new_gun.clone();
            self.weapon_override = true;
        }
        if !self.weapon_override
            && let Some(pawn) = player_pawn
        {
            match resolve_equipped_weapon(&self.world, pawn) {
                Ok(eq) if self.resolved_weapon_obj != Some(eq.weapon) => {
                    self.resolved_weapon_obj = Some(eq.weapon);
                    self.gun = Gun::new(Ok(eq.stats));
                }
                Ok(_) | Err(VmError::NotYet(_)) => {}
                Err(e) => diagnostics.push(vm_stop(req.step, "weapon_resolve", &e)),
            }
        }

        if !req.fly_active && req.reload_pressed && self.gun.begin_reload() {
            arms_trigger = Some(ArmsAction::Reload);
        }

        let fire_held = !req.fly_active && req.fire_held;
        let might_fire = !self.gun.is_reloading() && (fire_held || self.gun.burst().active());
        let targets = if might_fire {
            self.collect_live_combat_targets(req.step, player_pawn, &mut diagnostics)
        } else {
            Vec::new()
        };

        let was_reloading = self.gun.is_reloading();
        let mut shot_out: Option<Shot> = None;
        let mut shot_label: Option<String> = None;
        let mut pellet_impacts: Vec<([f32; 3], Option<[f32; 3]>)> = Vec::new();
        let mut combat_hits = 0u64;
        let mut combat_kills = 0u64;

        if let Some(combat_shot) = self.gun.step_combat(
            &self.collision,
            &targets,
            &mut self.world.vm.rng,
            fire_held,
            req.eye,
            req.mover_rotation,
            f64::from(req.dt),
            req.step,
        ) {
            arms_trigger = Some(ArmsAction::Fire);
            // Summarize the nearest hit across pellets for PlayStats / overlay impact marker, and record every pellet
            // endpoint/normal for 3D tracers & sparks.
            let mut best_hit: Option<(Option<ShotHit>, Option<String>, f64)> = None;
            for pellet in &combat_shot.pellets {
                match &pellet.target {
                    Some(TraceTarget::Pawn(ph)) => {
                        pellet_impacts.push((
                            [ph.point[0] as f32, ph.point[1] as f32, ph.point[2] as f32],
                            Some([ph.normal[0] as f32, ph.normal[1] as f32, ph.normal[2] as f32]),
                        ));
                        if best_hit.as_ref().is_none_or(|b| ph.distance < b.2) {
                            let label = object_label(&self.world.vm, ph.pawn);
                            best_hit = Some((
                                Some(ShotHit {
                                    point: ph.point,
                                    normal: ph.normal,
                                    brush: PAWN_HIT_BRUSH_SENTINEL,
                                    distance: ph.distance,
                                }),
                                Some(format!("pawn {label}")),
                                ph.distance,
                            ));
                        }
                    }
                    Some(TraceTarget::World(wh)) => {
                        pellet_impacts.push((
                            [wh.point[0] as f32, wh.point[1] as f32, wh.point[2] as f32],
                            Some([wh.normal[0] as f32, wh.normal[1] as f32, wh.normal[2] as f32]),
                        ));
                        if best_hit.as_ref().is_none_or(|b| wh.distance < b.2) {
                            best_hit = Some((Some(*wh), None, wh.distance));
                        }
                    }
                    None => {
                        let end = [
                            (combat_shot.origin[0] + pellet.direction[0] * combat_shot.range) as f32,
                            (combat_shot.origin[1] + pellet.direction[1] * combat_shot.range) as f32,
                            (combat_shot.origin[2] + pellet.direction[2] * combat_shot.range) as f32,
                        ];
                        pellet_impacts.push((end, None));
                    }
                }
            }
            let (primary_hit, primary_label) = match best_hit {
                Some((h, l, _)) => (h, l),
                None => (None, None),
            };
            shot_out = Some(Shot {
                step: combat_shot.step,
                origin: combat_shot.origin,
                direction: combat_shot.aim_direction,
                range: combat_shot.range,
                range_source: combat_shot.range_source,
                hit: primary_hit,
                damage: combat_shot.damage.clone(),
                projectiles: Some(combat_shot.pellets.len() as f64),
            });
            shot_label = primary_label;

            let any_pawn_hit = combat_shot
                .pellets
                .iter()
                .any(|p| matches!(p.target, Some(TraceTarget::Pawn(_))));
            if any_pawn_hit {
                let mut ctx = self.combat_ctx.clone();
                if ctx.instigator.is_none() {
                    ctx.instigator = player_ctrl;
                }
                if ctx.shooter_pawn.is_none() {
                    ctx.shooter_pawn = player_pawn;
                }
                if ctx.weapon.is_none() {
                    ctx.weapon = self.resolved_weapon_obj;
                }
                match dispatch_combat_shot(&mut self.world, &combat_shot, &ctx) {
                    Ok(dispatches) => {
                        combat_hits = dispatches.len() as u64;
                        combat_kills = dispatches.iter().filter(|d| d.killed).count() as u64;
                    }
                    Err(e) => diagnostics.push(vm_stop(req.step, "combat_hit", &e)),
                }
            }
        }
        if !was_reloading && self.gun.is_reloading() {
            arms_trigger.get_or_insert(ArmsAction::Reload);
        }

        // 4b. Bridge host-resolved projectile, splash, Tediore throw, and elemental DOT hits into the live VM
        // combat/damage/death pipeline (`dispatch_pawn_hit` -> `ow_combat::hit::hit_with` -> `WillowPawn.TakeDamage`
        // -> `Died`, Second Wind, Fire Mission kill credit, XP, and loot drop; lane A1/A3, UNVERIFIED).
        for proj_hit in &req.host_projectile_hits {
            if !(proj_hit.damage.is_finite() && proj_hit.damage > 0.0) {
                continue;
            }
            let Some((victim, victim_loc)) =
                self.find_live_pawn_by_path(&proj_hit.target_path, player_pawn)
            else {
                continue;
            };
            let pawn_hit = PawnShotHit {
                pawn: victim,
                point: victim_loc,
                normal: [0.0, 0.0, 1.0],
                distance: 0.0,
                is_crit: proj_hit.is_crit,
                bone_name: None,
            };
            let mut ctx = self.combat_ctx.clone();
            if ctx.instigator.is_none() {
                ctx.instigator = player_ctrl;
            }
            if ctx.shooter_pawn.is_none() {
                ctx.shooter_pawn = player_pawn;
            }
            // Route pre-scaled projectile/splash/Tediore/DOT damage directly through `ow_combat::hit::hit_with`
            // rather than `plan_shot` / `process_instant_hit_bullet` (which only applies to instant-hit bullets
            // and would overwrite or suppress `proj_hit.damage` when `firing_mode == None`).
            ctx.firing_mode = None;
            if ctx.damage_source.is_none() {
                ctx.weapon = None;
            }
            match dispatch_pawn_hit(&mut self.world, &pawn_hit, proj_hit.damage, &ctx) {
                Ok(dispatch) => {
                    combat_hits = combat_hits.saturating_add(1);
                    if dispatch.killed {
                        combat_kills = combat_kills.saturating_add(1);
                    }
                }
                Err(e) => diagnostics.push(vm_stop(req.step, "combat_projectile_hit", &e)),
            }
        }
        if combat_kills > 0
            && let Some(slice) = self.fire_mission.as_ref()
        {
            self.last_mission_status = Some(format!("{:?}", slice.mission().status()));
        }

        // 5. Interactions (aimed pickup, interactive object, Fire mission, Phaselock cast & cooldown drain).
        let mut interact_used = false;
        let mut phaselock_cast = false;
        let pose = AimPose::new(req.eye, req.mover_rotation).ok();

        // Advance active Phaselock `FizzleOut` (`ReleaseBufferTime = 1.0 s`): pool drains from `max_cd` (`13.0 s`)
        // at `1.0 /s` during the 1.0 s window, then snaps immediately back to `0.0` (ready) at `EndSkill`.
        if req.dt > 0.0 && self.phaselock_fizzle_remaining > 0.0 {
            self.phaselock_fizzle_remaining -= req.dt;
            if self.phaselock_fizzle_remaining <= 1e-5 {
                self.phaselock_fizzle_remaining = 0.0;
                self.phaselock_fizzle_pool_remaining = 0.0;
                if self
                    .last_phaselock
                    .as_ref()
                    .is_some_and(|p| p.state_name.as_deref() == Some("Fizzled") && !p.lifted)
                {
                    self.last_phaselock = None;
                }
            } else {
                self.phaselock_fizzle_pool_remaining =
                    (self.phaselock_fizzle_pool_remaining - req.dt).max(0.0);
                if self
                    .last_phaselock
                    .as_ref()
                    .is_some_and(|p| p.state_name.as_deref() == Some("Fizzled") && !p.lifted)
                {
                    self.last_phaselock = Some(PhaselockHudState {
                        active_target: None,
                        state_name: Some("Fizzled".to_string()),
                        lifted: false,
                        on_cooldown: true,
                        duration_seconds: None,
                        cooldown_remaining: Some(self.phaselock_fizzle_pool_remaining),
                        cooldown_max: Some(self.phaselock_fizzle_pool_max),
                    });
                }
            }
        }

        // Drain Phaselock cooldown pool if active.
        let mut pool_cooldown: Option<(f32, Option<f32>)> = None;
        let cooldown_pool = self.phaselock_cooldown_pool.or_else(|| {
            player_ctrl.and_then(|c| read_scalar_object(&self.world.vm.space, c, "ActionSkillCooldownPool"))
        });
        if let Some(pool) = cooldown_pool
            && let Some(cur) = read_finite_float(&self.world.vm.space, pool, "CurrentValue")
            && cur > 0.0
        {
            let max = read_finite_float(&self.world.vm.space, pool, "MaxValue");
            if req.dt > 0.0 {
                match self.interact.drain_phaselock_cooldown(&mut self.world.vm, pool, req.dt) {
                    Ok(drained) => {
                        let slot = self.last_phaselock.get_or_insert_with(PhaselockHudState::default);
                        slot.cooldown_remaining = Some(drained.after);
                        slot.cooldown_max = max.or(slot.cooldown_max);
                        slot.on_cooldown = drained.after > 0.0;
                        if drained.after > 0.0 {
                            pool_cooldown = Some((drained.after, max));
                        }
                    }
                    Err(e) => {
                        diagnostics.push(vm_stop(req.step, "phaselock_cooldown", &e));
                        pool_cooldown = Some((cur, max));
                    }
                }
            } else {
                pool_cooldown = Some((cur, max));
            }
        }

        // Read-only aimed target prompt scan.
        let live_pickups = self.collect_live_pickups();
        let mut target_prompt: Option<String> = None;
        let mut aimed_pickup: Option<ObjRef> = None;
        if let Some(pose) = pose {
            if !live_pickups.is_empty() {
                match self.interact.select_aimed_pickup(&self.world.vm, pose, &live_pickups) {
                    Ok(Some(cand)) => {
                        aimed_pickup = Some(cand.pickup);
                        target_prompt = Some(format!("Pick up {}", object_label(&self.world.vm, cand.pickup)));
                    }
                    Ok(None) => {}
                    Err(e) => diagnostics.push(vm_stop(req.step, "pickup_probe", &e)),
                }
            }
            if target_prompt.is_none() && !self.interactive_targets.is_empty() {
                match self.interact.select_usable_interactive(
                    &self.world.vm,
                    pose,
                    &self.interactive_targets,
                    true,
                ) {
                    Ok(sel) => {
                        if let Some(actor) = sel.usable {
                            target_prompt = Some(format!("Use {}", object_label(&self.world.vm, actor)));
                        }
                    }
                    Err(e) => diagnostics.push(vm_stop(req.step, "interactive_probe", &e)),
                }
            }
        }

        // Handle Interact (`E` / scripted `interact`).
        if !req.fly_active && req.interact_pressed {
            let mut handled = false;
            if let (Some(pose), Some(ctrl)) = (pose, player_ctrl) {
                let has_pickup_slot = aimed_pickup.is_some()
                    || read_scalar_object(&self.world.vm.space, ctrl, "CurrentSeenPickupable").is_some()
                    || read_scalar_object(&self.world.vm.space, ctrl, "CurrentTouchedPickupable").is_some();
                if has_pickup_slot {
                    let has_hud = read_scalar_object(&self.world.vm.space, ctrl, "myHUD").is_some();
                    let take_res = if has_hud {
                        self.interact
                            .use_aimed_pickup(&mut self.world.vm, ctrl, pose, true)
                            .map(|o| o.take)
                    } else if let Some(pickup) = aimed_pickup {
                        // Without a live HUD actor to populate `CurrentSeenPickupable`, sync the aimed pickup into
                        // `ctrl.CurrentSeenPickupable` after write-free preflight so Link 7 aimed-over-touched
                        // priority holds (host stand-in, UNVERIFIED in game).
                        match sync_seen_pickupable(&mut self.world.vm, ctrl, pickup) {
                            Ok(()) => self.interact.take_pickup(&mut self.world.vm, ctrl, true),
                            Err(e) => Err(e),
                        }
                    } else {
                        self.interact.take_pickup(&mut self.world.vm, ctrl, true)
                    };
                    match take_res {
                        Ok(PickupTakeOutcome::Attempted {
                            target_pickup,
                            pickup_destroyed,
                            item_in_inventory,
                            ..
                        }) => {
                            handled = true;
                            interact_used = true;
                            self.last_interact_status = Some(format!(
                                "pickup {} (destroyed={pickup_destroyed}, in_inventory={item_in_inventory})",
                                object_label(&self.world.vm, target_pickup)
                            ));
                            if item_in_inventory {
                                // Re-check active equipped weapon next tick.
                                self.resolved_weapon_obj = None;
                            }
                        }
                        Ok(PickupTakeOutcome::NothingToTake) => {}
                        Err(e) => {
                            handled = true;
                            diagnostics.push(vm_stop(req.step, "interact_pickup", &e));
                        }
                    }
                }
                if !handled && !self.interactive_targets.is_empty() {
                    match self.interact.select_usable_interactive(
                        &self.world.vm,
                        pose,
                        &self.interactive_targets,
                        true,
                    ) {
                        Ok(sel) => {
                            if let Some(target) = sel.usable {
                                match self
                                    .interact
                                    .use_interactive_object(&mut self.world.vm, ctrl, target, UT_PRIMARY)
                                {
                                    Ok(out) => {
                                        handled = true;
                                        interact_used = out.used;
                                        if out.used {
                                            let _ = crate::world::fire_used_event(
                                                &mut self.world.vm,
                                                out.target,
                                                player_pawn.or(Some(ctrl)),
                                            );
                                        }
                                        self.last_interact_status = Some(format!(
                                            "used {} (ok={})",
                                            object_label(&self.world.vm, out.target),
                                            out.used
                                        ));
                                    }
                                    Err(e) => {
                                        handled = true;
                                        diagnostics.push(vm_stop(req.step, "interact_object", &e));
                                    }
                                }
                            }
                        }
                        Err(e) => diagnostics.push(vm_stop(req.step, "interact_select", &e)),
                    }
                }
            }
            if !handled && let Some(slice) = self.fire_mission.as_mut() {
                let completed = &self.completed_missions;
                let action = match slice.mission().status() {
                    MissionStatus::NotStarted => FireMissionAction::Accept { completed },
                    MissionStatus::ReadyToTurnIn => FireMissionAction::TurnIn,
                    _ => FireMissionAction::UseGiver { completed },
                };
                match self.interact.interact_fire_mission(&mut self.world.vm, slice, action) {
                    Ok(out) => {
                        interact_used = out.changed;
                        self.last_mission_status = Some(format!("{:?}", out.status));
                        self.last_interact_status = Some(format!("mission {:?}", out.status));
                    }
                    Err(e) => diagnostics.push(GameplayStop {
                        step: req.step,
                        subsystem: "interact_mission".into(),
                        not_yet: matches!(e, ow_mission::tracker::MissionError::Vm(VmError::NotYet(_))),
                        partial_writes: false,
                        message: e.to_string(),
                    }),
                }
            }
        }

        // Handle Action Skill / Phaselock (`F` / scripted `phaselock`).
        if !req.fly_active
            && req.phaselock_pressed
            && self.phaselock_fizzle_remaining <= 0.0
            && let (Some(pose), Some(ctrl), Some(pawn)) = (pose, player_ctrl, player_pawn)
        {
            let candidates = self.collect_phaselock_candidates(Some(pawn));
            let picked = match self
                .interact
                .select_phaselock_target(&self.world.vm, pose, &candidates)
            {
                Ok(pick) => pick.map(|p| p.pawn),
                Err(e) => {
                    diagnostics.push(vm_stop(req.step, "phaselock_target", &e));
                    None
                }
            };
            if picked.is_none() {
                // No valid hostile enemy targeted: enter authentic BL2 `FizzleOut` (`ReleaseBufferTime = 1.0 s`)
                // only when ready — never clobber an already-active lock or real cooldown HUD state.
                let already_active = self.last_phaselock.as_ref().is_some_and(|p| p.lifted);
                let on_cooldown =
                    self.last_phaselock.as_ref().is_some_and(|p| p.on_cooldown) || pool_cooldown.is_some();
                if !already_active && !on_cooldown {
                    let max_cd = cooldown_pool
                        .and_then(|pool| read_finite_float(&self.world.vm.space, pool, "MaxValue"))
                        .filter(|&m| m > 0.0)
                        .or_else(|| {
                            self.last_phaselock
                                .as_ref()
                                .and_then(|p| p.cooldown_max)
                                .filter(|&m| m > 0.0)
                        })
                        .unwrap_or(crate::loadout::PHASELOCK_COOLDOWN_SECONDS);
                    self.phaselock_fizzle_remaining = crate::loadout::PHASELOCK_RELEASE_BUFFER_SECONDS;
                    self.phaselock_fizzle_pool_max = max_cd;
                    self.phaselock_fizzle_pool_remaining = max_cd;
                    arms_trigger = Some(ArmsAction::PhaselockMiss);
                    self.last_phaselock = Some(PhaselockHudState {
                        active_target: None,
                        state_name: Some("Fizzled".to_string()),
                        lifted: false,
                        on_cooldown: true,
                        duration_seconds: None,
                        cooldown_remaining: Some(max_cd),
                        cooldown_max: Some(max_cd),
                    });
                } else if let Some((rem, max)) = pool_cooldown
                    && !already_active
                    && !self.last_phaselock.as_ref().is_some_and(|p| p.on_cooldown)
                {
                    self.phaselock_fizzle_remaining = 0.0;
                    self.phaselock_fizzle_pool_remaining = 0.0;
                    self.last_phaselock = Some(PhaselockHudState {
                        active_target: None,
                        state_name: Some("Cooldown".to_string()),
                        lifted: false,
                        on_cooldown: true,
                        duration_seconds: None,
                        cooldown_remaining: Some(rem),
                        cooldown_max: max,
                    });
                }
            } else {
                let mut cast_req = match self.phaselock_skill {
                    Some(skill) => PhaselockCastRequest::lift(ctrl, pawn, skill, picked),
                    None => PhaselockCastRequest::start_action_skill(ctrl, pawn, None, picked),
                };
                if let Some(pool) = self.phaselock_cooldown_pool {
                    cast_req = cast_req.with_cooldown_pool(pool);
                }
                match self.interact.cast_phaselock(&mut self.world.vm, &cast_req) {
                    Ok(PhaselockCastOutcome::Cast(state)) => {
                        phaselock_cast = true;
                        arms_trigger = Some(ArmsAction::PhaselockCast);
                        self.phaselock_fizzle_remaining = 0.0;
                        self.phaselock_fizzle_pool_remaining = 0.0;
                        self.last_phaselock = Some(PhaselockHudState {
                            active_target: state.active_target.map(|t| object_label(&self.world.vm, t)),
                            state_name: state.state_name,
                            lifted: state.lifted,
                            on_cooldown: state.cooldown_remaining.is_some_and(|r| r > 0.0),
                            duration_seconds: state.duration_seconds,
                            cooldown_remaining: state.cooldown_remaining,
                            cooldown_max: state.cooldown_max,
                        });
                    }
                    Ok(PhaselockCastOutcome::OnCooldown { remaining, max }) => {
                        self.phaselock_fizzle_remaining = 0.0;
                        self.phaselock_fizzle_pool_remaining = 0.0;
                        self.last_phaselock = Some(PhaselockHudState {
                            active_target: None,
                            state_name: None,
                            lifted: false,
                            on_cooldown: true,
                            duration_seconds: None,
                            cooldown_remaining: Some(remaining),
                            cooldown_max: Some(max),
                        });
                    }
                    Err(e) => diagnostics.push(vm_stop(req.step, "phaselock_cast", &e)),
                }
            }
        }

        // 6. Step DownController (FFYL / bleed-out / station respawn handoff).
        let mut respawn_handoff: Option<RespawnHandoff> = None;
        if req.dt > 0.0
            && let Some(pawn) = player_pawn
            && has_prop(&self.world.vm.space, pawn, "bIsInjured")
        {
            match self
                .down
                .step(&mut self.world, pawn, player_ctrl, f64::from(req.dt))
            {
                Ok(report) => {
                    respawn_handoff = report.handoff;
                }
                Err(e) => diagnostics.push(vm_stop(req.step, "down", &e)),
            }
        }

        // 7. Detect authoritative world teleport/displacement when no explicit RespawnHandoff occurred.
        let mut authoritative_teleport: Option<([f32; 3], Rotator)> = None;
        if respawn_handoff.is_none()
            && let (Some(pushed), Some(pawn)) = (pushed_loc, player_pawn)
            && let Ok((post_loc, post_rot)) = read_transform(&self.world.vm.space, pawn)
        {
            let dx = (post_loc[0] - pushed[0]).abs();
            let dy = (post_loc[1] - pushed[1]).abs();
            let dz = (post_loc[2] - pushed[2]).abs();
            if dx > AUTHORITATIVE_TELEPORT_EPSILON
                || dy > AUTHORITATIVE_TELEPORT_EPSILON
                || dz > AUTHORITATIVE_TELEPORT_EPSILON
            {
                authoritative_teleport = Some((post_loc, post_rot));
            }
        }

        // 8. Fused readback of WorldFrame, rich WorldPawnSnapshots, and pawn health over cached pawns/pickups,
        // plus WorldMissionBridge outputs, HudSnapshot, and UI.
        let (pawn_snapshots, pawn_health) = match self.read_back_world_frame_and_snapshots(player_pawn) {
            Ok(res) => res,
            Err(e) => {
                diagnostics.push(vm_stop(req.step, "world_readback", &e));
                self.collect_pawn_snapshots_and_health(player_pawn)
            }
        };
        if arms_trigger.is_some() {
            self.last_arms_action = arms_trigger;
        }

        let kismet_out = crate::world::kismet_runtime::take_frame_outputs(&self.world.vm);
        if let Some(provider) = &self.level_collision_provider {
            for toggle in &kismet_out.collision_toggles {
                let _ = provider.set_dynamic_blocking_volume_enabled(&toggle.actor_path, toggle.enabled);
            }
        }

        let (mission_events, behavior_effects, active_missions) =
            match self.mission_bridge.try_borrow_mut() {
                Ok(mut bridge) => (
                    bridge.drain_events(),
                    bridge.drain_effects(),
                    bridge.active_mission_snapshots(),
                ),
                Err(_) => (Vec::new(), Vec::new(), Vec::new()),
            };
        if self.fire_mission.is_none()
            && let Some(primary) = active_missions.first()
        {
            self.last_mission_status = Some(format!("{}: {:?}", primary.name, primary.status));
        }

        let hud = self.build_hud_snapshot(target_prompt);
        let ui = if self.ui.player().movie_count() > 0 {
            Some(self.ui.step(req.dt, Some(&hud)))
        } else {
            None
        };

        let reload_progress = self.gun.reload_state().map(|r| {
            if r.duration > 0.0 && r.elapsed.is_finite() {
                (r.elapsed / r.duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        });

        GameplayStepReply {
            world_frame: self.world_frame.clone(),
            pawn_snapshots,
            pawn_health,
            down_state: self.down.state().clone(),
            down_constraints: self.down.constraints(),
            respawn_handoff,
            authoritative_teleport,
            shot: shot_out,
            shot_label,
            pellet_impacts,
            reload_progress,
            combat_hits,
            combat_kills,
            interact_used,
            phaselock_cast,
            arms_trigger,
            hud,
            ui,
            matinee_presentation: kismet_out.matinee_presentation,
            kismet_dialogs: kismet_out.dialogs,
            kismet_camera_fade: kismet_out.camera_fade,
            kismet_population_cmds: kismet_out.population_cmds,
            kismet_ai_cmds: kismet_out.ai_cmds,
            kismet_mission_cmds: kismet_out.mission_cmds,
            kismet_door_cmds: kismet_out.door_cmds,
            kismet_collision_toggles: kismet_out.collision_toggles,
            visibility_overrides: kismet_out.visibility_overrides,
            switch_commands: kismet_out.switch_cmds,
            attachment_commands: kismet_out.attachment_cmds,
            cinematic_mode: kismet_out.cinematic_mode,
            input_locked: kismet_out.input_locked,
            kismet_diagnostics: kismet_out.diagnostics,
            mission_events,
            behavior_effects,
            active_missions,
            off_service_telemetry: drain_off_service_telemetry(&self.world.vm),
            diagnostics,
        }
    }
}

impl GameplayStep for GameplayWorld {
    fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
        self.step_inner(req)
    }

    fn initial_frame(&self) -> WorldFrame {
        self.world_frame.clone()
    }

    fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        let (_, pawn) = self.resolve_player_handles();
        self.collect_pawn_snapshots(pawn)
    }

    fn initial_down_constraints(&self) -> DownConstraints {
        self.down.constraints()
    }

    fn initial_hud(&self) -> HudSnapshot {
        self.build_hud_snapshot(None)
    }

    fn initial_ui(&self) -> Option<UiSnapshot> {
        // Non-mutating summary when queried before stepping; active movies report via step().
        let player = self.ui.player();
        if player.movie_count() == 0 {
            return None;
        }
        let movies = player
            .active_handles()
            .into_iter()
            .map(|h| crate::sim::MovieStatus {
                handle: h.raw(),
                path: player.movie_path(h).unwrap_or_default().to_string(),
                paused: player.is_paused(h).unwrap_or(false),
                frames_stepped: player.frames_stepped(h).unwrap_or(0),
            })
            .collect();
        Some(UiSnapshot {
            backend_wgpu: player.is_wgpu(),
            movies,
            ..UiSnapshot::default()
        })
    }

    fn initial_kismet_active(&self) -> bool {
        self.is_kismet_runtime_active()
    }

    fn initial_active_missions(&self) -> Vec<ActiveMissionSnapshot> {
        self.mission_bridge
            .try_borrow()
            .map(|b| b.active_mission_snapshots())
            .unwrap_or_default()
    }

    fn seed_white_camera_fade(&mut self, alpha: f32) {
        GameplayWorld::seed_white_camera_fade(self, alpha);
    }

    fn fire_kismet_touch_actor(&mut self, actor_name: &str) {
        let (player_ctrl, player_pawn) = self.resolve_player_handles();
        let instigator = player_pawn.or(player_ctrl);
        if let Some(actor_obj) = self.resolve_actor_by_path_or_leaf(actor_name) {
            let _ = crate::world::fire_touch_event(&mut self.world.vm, actor_obj, instigator);
        }
    }

    fn fire_kismet_used_actor(&mut self, actor_name: &str) {
        let (player_ctrl, player_pawn) = self.resolve_player_handles();
        let instigator = player_pawn.or(player_ctrl);
        if let Some(actor_obj) = self.resolve_actor_by_path_or_leaf(actor_name) {
            let _ = crate::world::fire_used_event(&mut self.world.vm, actor_obj, instigator);
        }
    }

    fn queue_command(&mut self, cmd: GameplayStepCmd) {
        GameplayWorld::queue_command(self, cmd);
    }

    fn sync_golden_keys(&mut self, count: u32) {
        let _ = GameplayWorld::sync_golden_keys(self, count);
    }
}

// ------------------------------------------------------------------------------------------------------ threaded link

/// Builder closure executed on the dedicated `ow-world` thread (with `ow_vm::interp::STACK_SIZE`).
pub type GameplayBuilder = Box<dyn FnOnce() -> Result<(GameplayWorld, LoadSummary), String> + Send>;

enum LinkRequest {
    Step(GameplayStepRequest),
    SeedWhiteCameraFade(f32),
    FireKismetTouch(String),
    FireKismetUsed(String),
    Command(GameplayStepCmd),
    SyncGoldenKeys(u32),
}

/// Threaded host link owning a [`GameplayWorld`] on a deep-stack `ow-world` worker thread and serving
/// [`GameplayStep`] over strictly `Send` channels (decision D18).
pub struct GameplayWorldLink {
    requests: Option<Sender<LinkRequest>>,
    replies: Receiver<GameplayStepReply>,
    thread: Option<JoinHandle<()>>,
    initial: InitialGameplayState,
    last: GameplayStepReply,
}

/// Clears every per-tick transient combat, teleport, Kismet, Matinee, and mission/behavior field on
/// a cached [`GameplayStepReply`] so worker panic, stop, or map-transition teardown can NEVER
/// re-emit stale shots, kills, teleports, or mission events on subsequent frames (**UNVERIFIED**).
fn clear_transient_reply_state(reply: &mut GameplayStepReply) {
    reply.pawn_health.clear();
    reply.respawn_handoff = None;
    reply.authoritative_teleport = None;
    reply.shot = None;
    reply.shot_label = None;
    reply.pellet_impacts.clear();
    reply.reload_progress = None;
    reply.combat_hits = 0;
    reply.combat_kills = 0;
    reply.interact_used = false;
    reply.phaselock_cast = false;
    reply.arms_trigger = None;
    reply.kismet_dialogs.clear();
    reply.kismet_camera_fade = None;
    reply.kismet_population_cmds.clear();
    reply.kismet_ai_cmds.clear();
    reply.kismet_mission_cmds.clear();
    reply.kismet_door_cmds.clear();
    reply.kismet_collision_toggles.clear();
    reply.visibility_overrides.clear();
    reply.switch_commands.clear();
    reply.attachment_commands.clear();
    reply.cinematic_mode = None;
    reply.input_locked = None;
    reply.matinee_presentation = crate::world::matinee::MatineePresentationFrame::default();
    reply.mission_events.clear();
    reply.behavior_effects.clear();
    reply.active_missions.clear();
    reply.off_service_telemetry = OffServiceDrainTelemetry::default();
}

impl GameplayWorldLink {
    /// Returns `true` while the dedicated `ow-play-world` worker thread and request channel are live.
    pub fn is_alive(&self) -> bool {
        self.requests.is_some() && self.thread.is_some()
    }

    /// Deterministically closes the request channel, joins the worker thread, and clears all
    /// transient cached frame state so map transitions never race an old map's VM thread
    /// (**UNVERIFIED** host lifecycle helper).
    pub fn shutdown(&mut self) {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        clear_transient_reply_state(&mut self.last);
        self.last.diagnostics.clear();
    }

    /// Spawns the dedicated `ow-world` thread, builds the [`GameplayWorld`] via `build`, and returns the
    /// ready link together with the map's [`LoadSummary`].
    pub fn spawn(build: GameplayBuilder) -> Result<(Self, LoadSummary), String> {
        let (req_tx, req_rx) = mpsc::channel::<LinkRequest>();
        let (rep_tx, rep_rx) = mpsc::channel::<GameplayStepReply>();
        let (load_tx, load_rx) = mpsc::channel::<Result<(LoadSummary, InitialGameplayState), String>>();
        let thread = std::thread::Builder::new()
            .name("ow-play-world".into())
            .stack_size(ow_vm::interp::STACK_SIZE)
            .spawn(move || serve_gameplay(build, &load_tx, &req_rx, &rep_tx))
            .map_err(|e| format!("cannot start the gameplay world thread: {e}"))?;
        let (summary, initial) = match load_rx.recv() {
            Ok(Ok(loaded)) => loaded,
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(e);
            }
            Err(_) => {
                return Err(match thread.join() {
                    Err(_) => "the gameplay world thread panicked before loading".into(),
                    Ok(()) => "the gameplay world thread stopped before loading".into(),
                });
            }
        };
        let last = GameplayStepReply {
            world_frame: initial.frame.clone(),
            pawn_snapshots: initial.pawn_snapshots.clone(),
            down_constraints: initial.down_constraints,
            hud: initial.hud.clone(),
            ui: initial.ui.clone(),
            active_missions: initial.active_missions.clone(),
            ..GameplayStepReply::default()
        };
        Ok((
            Self {
                requests: Some(req_tx),
                replies: rep_rx,
                thread: Some(thread),
                initial,
                last,
            },
            summary,
        ))
    }
}

/// Updates only the lightweight scalar/halt fallback fields retained on [`GameplayWorldLink::last`] so 60 Hz
/// happy-path replies never deep-clone `pawn_snapshots`, `world_frame.pawns`, or transient Kismet/mission queues.
fn update_link_fallback(last: &mut GameplayStepReply, reply: &GameplayStepReply) {
    last.world_frame.ticks = reply.world_frame.ticks;
    last.world_frame.time_seconds = reply.world_frame.time_seconds;
    last.world_frame.delta_seconds = reply.world_frame.delta_seconds;
    if last.world_frame.halted.is_none() && reply.world_frame.halted.is_some() {
        last.world_frame.halted = reply.world_frame.halted.clone();
    }
    last.down_constraints = reply.down_constraints;
    last.down_state = reply.down_state.clone();
    last.hud.health = reply.hud.health;
    last.hud.max_health = reply.hud.max_health;
    last.hud.shield = reply.hud.shield;
    last.hud.max_shield = reply.hud.max_shield;
    last.hud.exp_level = reply.hud.exp_level;
    last.hud.ammo_in_clip = reply.hud.ammo_in_clip;
    last.hud.ammo_clip_size = reply.hud.ammo_clip_size;
    last.hud.ammo_total = reply.hud.ammo_total;
    last.hud.reloading = reply.hud.reloading;
    last.hud.down_phase = reply.hud.down_phase;
    last.hud.bleedout_remaining = reply.hud.bleedout_remaining;
    last.hud.active_arms_action = reply.hud.active_arms_action;
    last.hud.world_ticks = reply.hud.world_ticks;
    if last.hud.world_halted.is_none() && reply.hud.world_halted.is_some() {
        last.hud.world_halted = reply.hud.world_halted.clone();
    }
}

impl GameplayStep for GameplayWorldLink {
    fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
        let sent = self
            .requests
            .as_ref()
            .is_some_and(|tx| tx.send(LinkRequest::Step(req.clone())).is_ok());
        match sent.then(|| self.replies.recv().ok()).flatten() {
            Some(reply) => {
                update_link_fallback(&mut self.last, &reply);
                reply
            }
            None => {
                // Close the request channel immediately so subsequent commands/steps never target a
                // dead worker, and preserve the original panic/stop halt reason across frames.
                self.requests = None;
                let why = if let Some(existing) = self.last.world_frame.halted.as_ref() {
                    existing.message.clone()
                } else {
                    match self.thread.take().map(JoinHandle::join) {
                        Some(Err(_)) => "the gameplay world thread panicked".to_string(),
                        _ => "the gameplay world thread stopped".to_string(),
                    }
                };
                if self.last.world_frame.halted.is_none() {
                    self.last.world_frame.halted = Some(Halt {
                        tick: self.last.world_frame.ticks + 1,
                        message: why.clone(),
                        not_yet: false,
                        partial_writes: true,
                    });
                }
                self.last.hud.world_halted = Some(why.clone());
                self.last.diagnostics = vec![GameplayStop {
                    step: req.step,
                    subsystem: "world_thread".into(),
                    not_yet: false,
                    partial_writes: true,
                    message: why,
                }];
                clear_transient_reply_state(&mut self.last);
                self.last.clone()
            }
        }
    }

    fn initial_frame(&self) -> WorldFrame {
        self.initial.frame.clone()
    }

    fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        self.initial.pawn_snapshots.clone()
    }

    fn initial_down_constraints(&self) -> DownConstraints {
        self.initial.down_constraints
    }

    fn initial_hud(&self) -> HudSnapshot {
        self.initial.hud.clone()
    }

    fn initial_ui(&self) -> Option<UiSnapshot> {
        self.initial.ui.clone()
    }

    fn initial_kismet_active(&self) -> bool {
        self.initial.kismet_active
    }

    fn initial_active_missions(&self) -> Vec<ActiveMissionSnapshot> {
        self.initial.active_missions.clone()
    }

    fn seed_white_camera_fade(&mut self, alpha: f32) {
        if let Some(tx) = self.requests.as_ref() {
            let _ = tx.send(LinkRequest::SeedWhiteCameraFade(alpha));
        }
    }

    fn fire_kismet_touch_actor(&mut self, actor_name: &str) {
        if let Some(tx) = self.requests.as_ref() {
            let _ = tx.send(LinkRequest::FireKismetTouch(actor_name.to_string()));
        }
    }

    fn fire_kismet_used_actor(&mut self, actor_name: &str) {
        if let Some(tx) = self.requests.as_ref() {
            let _ = tx.send(LinkRequest::FireKismetUsed(actor_name.to_string()));
        }
    }

    fn queue_command(&mut self, cmd: GameplayStepCmd) {
        if let Some(tx) = self.requests.as_ref() {
            let _ = tx.send(LinkRequest::Command(cmd));
        }
    }

    fn sync_golden_keys(&mut self, count: u32) {
        if let Some(tx) = self.requests.as_ref() {
            let _ = tx.send(LinkRequest::SyncGoldenKeys(count));
        }
    }
}

impl Drop for GameplayWorldLink {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve_gameplay(
    build: GameplayBuilder,
    load: &Sender<Result<(LoadSummary, InitialGameplayState), String>>,
    requests: &Receiver<LinkRequest>,
    replies: &Sender<GameplayStepReply>,
) {
    let (mut gw, summary) = match build() {
        Ok(built) => built,
        Err(e) => {
            let _ = load.send(Err(e));
            return;
        }
    };
    let initial = gw.initial_state();
    if load.send(Ok((summary, initial))).is_err() {
        return;
    }
    while let Ok(req) = requests.recv() {
        match req {
            LinkRequest::Step(step_req) => {
                let reply = gw.step_gameplay(&step_req);
                if replies.send(reply).is_err() {
                    return;
                }
            }
            LinkRequest::SeedWhiteCameraFade(alpha) => {
                gw.seed_white_camera_fade(alpha);
            }
            LinkRequest::FireKismetTouch(actor_name) => {
                GameplayStep::fire_kismet_touch_actor(&mut gw, &actor_name);
            }
            LinkRequest::FireKismetUsed(actor_name) => {
                GameplayStep::fire_kismet_used_actor(&mut gw, &actor_name);
            }
            LinkRequest::Command(cmd) => {
                GameplayStep::queue_command(&mut gw, cmd);
            }
            LinkRequest::SyncGoldenKeys(count) => {
                GameplayStep::sync_golden_keys(&mut gw, count);
            }
        }
    }
}

/// Builds an installed `ParityMode::Off` [`GameplayWorld`] from `cooked` and `map` (runs on the world thread),
/// automatically registering cooked `MissionDefinition` entries from [`LoadedLevelPackages`] into
/// [`WorldMissionBridge`].
#[allow(clippy::too_many_arguments)]
pub fn build_installed_gameplay(
    cooked: PathBuf,
    map: String,
    collision: CollisionWorld,
    nav_map: NavMap,
    gun: Gun,
    weapon_override: bool,
    ui_movies: Vec<MovieDescriptor>,
) -> Result<(GameplayWorld, LoadSummary), String> {
    build_installed_gameplay_with_collision(
        cooked,
        map,
        collision,
        None,
        nav_map,
        gun,
        weapon_override,
        ui_movies,
    )
}

/// Builds an installed `ParityMode::Off` [`GameplayWorld`] with an optional shared 3D [`LevelCollision`]
/// installed via [`LevelCollisionProvider`] (default `None` preserves existing behavior) and registers cooked
/// `MissionDefinition` entries from [`LoadedLevelPackages`] into [`WorldMissionBridge`] (Wave A3; **UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub fn build_installed_gameplay_with_collision(
    cooked: PathBuf,
    map: String,
    collision: CollisionWorld,
    level_collision: Option<Arc<RwLock<LevelCollision>>>,
    nav_map: NavMap,
    gun: Gun,
    weapon_override: bool,
    ui_movies: Vec<MovieDescriptor>,
) -> Result<(GameplayWorld, LoadSummary), String> {
    build_installed_gameplay_with_hydration(
        cooked,
        map,
        collision,
        level_collision,
        nav_map,
        gun,
        weapon_override,
        ui_movies,
        None,
        None,
    )
}

/// Builds an installed `ParityMode::Off` [`GameplayWorld`] and hydrates BOTH [`WorldMissionBridge`]
/// and [`crate::world::kismet_runtime::KismetRuntime`] from `campaign_hydration` (plus optional
/// resolved checkpoint `initial_spawn_pose`) BEFORE the first `KismetRuntime::tick()` (`UNVERIFIED`).
#[allow(clippy::too_many_arguments)]
pub fn build_installed_gameplay_with_hydration(
    cooked: PathBuf,
    map: String,
    collision: CollisionWorld,
    level_collision: Option<Arc<RwLock<LevelCollision>>>,
    nav_map: NavMap,
    gun: Gun,
    weapon_override: bool,
    ui_movies: Vec<MovieDescriptor>,
    campaign_hydration: Option<ow_save::CampaignSaveState>,
    initial_spawn_pose: Option<([f32; 3], Rotator)>,
) -> Result<(GameplayWorld, LoadSummary), String> {
    let map_for_hydration = map.clone();
    let (world, summary) = build_installed(cooked, map, ParityMode::Off)?;
    let mut gw = GameplayWorld::new(world, collision, nav_map, gun, weapon_override)
        .map_err(|e| format!("initialising gameplay world: {e}"))?;
    if let Some(col) = level_collision {
        // `build_installed` already installed the live Matinee-backed physics step on `world`, so attach
        // `LevelCollisionProvider` directly without attempting to replace `world`'s physics step.
        gw.install_level_collision_inner(col, false)
            .map_err(|e| format!("installing level collision provider: {e}"))?;
    }
    let _ = gw.register_world_missions_from_summary(&summary);
    if let Some(ref campaign) = campaign_hydration {
        let _ = gw.hydrate_from_campaign_save(&map_for_hydration, campaign);
    }
    if let Some((loc, rot)) = initial_spawn_pose {
        let _ = gw.set_initial_player_spawn_pose(loc, rot);
    }
    for desc in &ui_movies {
        gw.load_ui_movie(desc)
            .map_err(|e| format!("loading headless UI movie {}: {e}", desc.path))?;
    }
    Ok((gw, summary))
}

// ------------------------------------------------------------------------------------------------------ VM helpers

/// Registers host-level `ParityMode::Off` presentation-only and offline-telemetry natives required by live map actor
/// timers:
/// - `Engine.SkeletalMeshComponent.Blink(float,float)`: eyelid blink animation presentation no-op (`WillowPawn.TryBlink`,
///   read from `WillowGame.upk`).
/// - `WillowGame.WillowLeviathanService.IsLeviathanEnabled()`: offline single-player telemetry gate returning `false`
///   (matches `WillowLeviathanService.NewPlaySession(object)` in `crate::world`).
///
/// Keep-existing: never overrides an already-bound handler. Refuses `ParityMode::Reference` write-free.
/// **UNVERIFIED** in the running game.
fn register_gameplay_presentation_natives(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read(
            "register_gameplay_presentation_natives requires ParityMode::Off (Reference unchanged)",
            RECORD,
        )
        .into());
    }
    if !vm.is_bound_in("Engine", "SkeletalMeshComponent.Blink(float,float)") {
        vm.register_native_in(
            "Engine",
            "SkeletalMeshComponent.Blink(float,float)",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(NotYet::not_ported(
                        "SkeletalMeshComponent.Blink under ParityMode::Reference",
                        RECORD,
                    )
                    .into());
                }
                let me = c.this.ok_or_else(|| {
                    bad_sync("SkeletalMeshComponent.Blink", "called without a SkeletalMeshComponent receiver")
                })?;
                if c.vm.space.heap.get(me)?.destroyed {
                    return Err(bad_sync(
                        "SkeletalMeshComponent.Blink",
                        "receiver SkeletalMeshComponent is destroyed",
                    ));
                }
                for idx in 0..c.arg_count() {
                    match c.arg(idx)? {
                        Value::Float(f) if f.is_finite() => {}
                        Value::Float(f) => {
                            return Err(bad_sync(
                                "SkeletalMeshComponent.Blink",
                                format!("arg {idx} is not finite ({f})"),
                            ));
                        }
                        other => {
                            return Err(bad_sync(
                                "SkeletalMeshComponent.Blink",
                                format!("arg {idx} holds {}, expected float", other.kind_name()),
                            ));
                        }
                    }
                }
                Ok(Value::None)
            }),
        )?;
    }
    if !vm.is_bound_in("WillowGame", "WillowLeviathanService.IsLeviathanEnabled()") {
        vm.register_native_in(
            "WillowGame",
            "WillowLeviathanService.IsLeviathanEnabled()",
            Rc::new(|c| {
                if c.vm.parity != ParityMode::Off {
                    return Err(NotYet::not_ported(
                        "WillowLeviathanService.IsLeviathanEnabled under ParityMode::Reference",
                        RECORD,
                    )
                    .into());
                }
                Ok(Value::Bool(false))
            }),
        )?;
    }
    // Register Off-mode `PlayerSkillTree` query/state natives (`GetSkillState`, `GetBranchState`, `GetTierState`,
    // `RegisterListener`, `UnRegisterListener`) keep-existing so live Phaselock skill-tree queries succeed without
    // shadowing any already-bound handler (UNVERIFIED).
    ow_vm::api::NativePack::register(&ow_skills::tree::Pack, vm)?;
    Ok(())
}

fn vm_stop(step: u64, subsystem: &str, err: &VmError) -> GameplayStop {
    let msg = err.to_string();
    let not_yet = matches!(err, VmError::NotYet(_));
    let partial_writes = msg.contains("stopped after partial writes:");
    GameplayStop {
        step,
        subsystem: subsystem.to_string(),
        not_yet,
        partial_writes,
        message: msg,
    }
}

fn bad_sync(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn check_resident_read_only(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let space = &vm.space;
    let obj = space.heap.get(o)?;
    if obj.destroyed {
        return Err(bad_sync(what, "object is destroyed"));
    }
    if vm.defs.is_unloaded(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} is an unloaded handle (a load is a write)", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    }
    if vm.defs.is_failed(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} failed to load", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    }
    let short = !matches!(obj.origin, Origin::Runtime)
        && space
            .classes
            .get_layout(obj.class)
            .is_none_or(|l| !l.is_defined() || obj.slots.len() < l.slot_count() as usize);
    if short {
        return Err(NotYet::not_read(
            format!("{what}: {} is a stand-in with no properties", ow_attr::eval::class_path(space, o)),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn has_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> bool {
    let Ok(obj) = space.heap.get(o) else {
        return false;
    };
    space.prop(obj.class, name).is_some()
}

fn read_scalar_prop(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<(PropId, Value)> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 {
        return None;
    }
    Some((p, space.read(o, PropAddr::scalar(p)).ok()?.clone()))
}

fn read_scalar_bool(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<bool> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return None;
    }
    match space.read(o, PropAddr::scalar(p)).ok()? {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

fn read_scalar_object(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<ObjRef> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return None;
    }
    match space.read(o, PropAddr::scalar(p)).ok()? {
        Value::Object(r) => *r,
        _ => None,
    }
}

fn read_finite_float(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<f32> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float | PropKind::FloatAttribute) {
        return None;
    }
    match space.read(o, PropAddr::scalar(p)).ok()? {
        Value::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

fn read_scalar_int_or_float(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<i32> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 {
        return None;
    }
    match (decl.kind.clone(), space.read(o, PropAddr::scalar(p)).ok()?) {
        (PropKind::Int | PropKind::IntAttribute, Value::Int(n)) => Some(*n),
        (PropKind::Byte { .. } | PropKind::ByteAttribute { .. }, Value::Byte(b)) => Some(i32::from(*b)),
        (PropKind::Float | PropKind::FloatAttribute, Value::Float(f)) if f.is_finite() => {
            let rounded = f64::from(*f).round();
            if (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&rounded) {
                Some(ow_core::num::trunc_i32_f64(rounded))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Read-only lookup of live player `WillowPlayerReplicationInfo.ExpLevel` via `controller.PlayerReplicationInfo`
/// (falling back to `pawn.PlayerReplicationInfo`; **UNVERIFIED** host read).
fn read_player_exp_level(space: &ObjectSpace, ctrl: Option<ObjRef>, pawn: Option<ObjRef>) -> Option<i32> {
    let is_live = |o: ObjRef| space.heap.get(o).is_ok_and(|obj| !obj.destroyed);
    let pri = ctrl
        .and_then(|c| read_scalar_object(space, c, "PlayerReplicationInfo"))
        .filter(|&o| is_live(o))
        .or_else(|| {
            pawn.and_then(|p| read_scalar_object(space, p, "PlayerReplicationInfo"))
                .filter(|&o| is_live(o))
        })?;
    read_scalar_int_or_float(space, pri, "ExpLevel")
}

fn read_pawn_health_pool(space: &ObjectSpace, o: ObjRef) -> Option<(f32, f32)> {
    let (_, val) = read_scalar_prop(space, o, "HealthPool")?;
    let r = ow_world::pools::read_ref(space, &val).ok()?;
    let (_, Some(pool)) = ow_world::pools::resolve(space, r).ok()? else {
        return None;
    };
    let cur = read_finite_float(space, pool, "CurrentValue")?;
    let max = read_finite_float(space, pool, "MaxValue").unwrap_or(cur).max(0.0);
    Some((cur, max))
}

fn read_pawn_health_value(space: &ObjectSpace, o: ObjRef) -> Option<f32> {
    read_pawn_health_pool(space, o).map(|(cur, _)| cur)
}

fn field_with_decl<'v>(
    space: &'v ObjectSpace,
    v: &'v Value,
    name: &str,
) -> Option<(&'v Value, &'v ow_object::layout::PropertyDecl)> {
    let s = v.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let (entry, decl) = layout.field(space.names.find(name)?)?;
    if decl.array_dim != 1 {
        return None;
    }
    Some((s.fields.get(usize::try_from(entry).ok()?)?, decl))
}

fn vector_of(space: &ObjectSpace, v: &Value) -> Option<[f32; 3]> {
    let mut out = [0.0f32; 3];
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        match field_with_decl(space, v, axis) {
            Some((Value::Float(f), d)) if matches!(d.kind, PropKind::Float) && f.is_finite() => out[i] = *f,
            _ => return None,
        }
    }
    Some(out)
}

fn rotator_of(space: &ObjectSpace, v: &Value) -> Option<Rotator> {
    let mut r = [0i32; 3];
    for (i, axis) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        match field_with_decl(space, v, axis) {
            Some((Value::Int(n), d)) if matches!(d.kind, PropKind::Int) => r[i] = *n,
            _ => return None,
        }
    }
    Some(Rotator::new(r[0], r[1], r[2]))
}

fn read_transform(space: &ObjectSpace, o: ObjRef) -> Result<([f32; 3], Rotator), &'static str> {
    let (_, loc) = read_scalar_prop(space, o, "Location").ok_or("no Location")?;
    let loc = vector_of(space, &loc).ok_or("its Location is not a vector")?;
    let (_, rot) = read_scalar_prop(space, o, "Rotation").ok_or("no Rotation")?;
    let rot = rotator_of(space, &rot).ok_or("its Rotation is not a rotator")?;
    Ok((loc, rot))
}

fn make_vector_value(space: &ObjectSpace, ty: StructId, coords: [f32; 3], what: &str) -> Result<Value, VmError> {
    let layout = space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad_sync(what, format!("Vector struct {ty:?} has no layout")))?;
    let mut fields = vec![Value::None; layout.slot_count() as usize];
    for (slot, decl) in layout.fields() {
        let name = space.names.text(decl.name);
        let val = if name.eq_ignore_ascii_case("X") {
            Value::Float(coords[0])
        } else if name.eq_ignore_ascii_case("Y") {
            Value::Float(coords[1])
        } else if name.eq_ignore_ascii_case("Z") {
            Value::Float(coords[2])
        } else {
            space.classes.zero_value(&decl.kind)
        };
        if let Some(target) = fields.get_mut(slot as usize) {
            *target = val;
        }
    }
    Ok(Value::structure(ty, fields))
}

fn make_rotator_value(space: &ObjectSpace, ty: StructId, rot: Rotator, what: &str) -> Result<Value, VmError> {
    let layout = space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad_sync(what, format!("Rotator struct {ty:?} has no layout")))?;
    let mut fields = vec![Value::None; layout.slot_count() as usize];
    for (slot, decl) in layout.fields() {
        let name = space.names.text(decl.name);
        let val = if name.eq_ignore_ascii_case("Pitch") {
            Value::Int(rot.pitch)
        } else if name.eq_ignore_ascii_case("Yaw") {
            Value::Int(rot.yaw)
        } else if name.eq_ignore_ascii_case("Roll") {
            Value::Int(rot.roll)
        } else {
            space.classes.zero_value(&decl.kind)
        };
        if let Some(target) = fields.get_mut(slot as usize) {
            *target = val;
        }
    }
    Ok(Value::structure(ty, fields))
}

/// Validates and writes `controller.CurrentSeenPickupable = Some(pickup)` in `ParityMode::Off` after write-free
/// preflight (`check_write_in`), so `E` interact without `myHUD` prioritizes the aimed pickup over any
/// `CurrentTouchedPickupable` decoy (host stand-in, UNVERIFIED in game).
fn sync_seen_pickupable(vm: &mut Vm, controller: ObjRef, pickup: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "sync_seen_pickupable";
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read(
            format!("{WHAT}: requires ParityMode::Off (Reference behaviour unchanged)"),
            RECORD,
        )
        .into());
    }
    check_resident_read_only(vm, controller, WHAT)?;
    check_resident_read_only(vm, pickup, WHAT)?;
    let ctrl_cls = vm.space.heap.get(controller)?.class;
    let p = vm.space.prop(ctrl_cls, "CurrentSeenPickupable").ok_or_else(|| {
        bad_sync(
            WHAT,
            format!("{} declares no CurrentSeenPickupable", ow_attr::eval::class_path(&vm.space, controller)),
        )
    })?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad_sync(WHAT, "CurrentSeenPickupable has no declaration"))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return Err(bad_sync(WHAT, "CurrentSeenPickupable is not a scalar object property"));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, controller, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: CurrentSeenPickupable was skipped when decoded"),
            RECORD,
        )
        .into());
    }
    let val = Value::Object(Some(pickup));
    vm.space
        .heap
        .check_write_in(&vm.space.classes, controller, PropAddr::scalar(p), &[], &val)?;
    vm.space.write(controller, PropAddr::scalar(p), val)?;
    Ok(())
}

/// Validates and pushes H4 `Mover` `(Location, Rotation, Velocity)` onto `pawn` (and `Rotation` onto
/// `controller` when declared) using write-free preflight (`check_write_in`) before committing any write.
fn push_mover_pose(
    vm: &mut Vm,
    pawn: ObjRef,
    controller: Option<ObjRef>,
    loc: [f32; 3],
    rot: Rotator,
    vel: [f32; 3],
) -> Result<(), VmError> {
    const WHAT: &str = "push_mover_pose";
    check_resident_read_only(vm, pawn, WHAT)?;
    let pawn_cls = vm.space.heap.get(pawn)?.class;
    let Some(pawn_base) = vm.space.classes.by_path(PAWN_CLASS) else {
        return Err(NotYet::not_read(format!("{WHAT}: {PAWN_CLASS} is not loaded"), RECORD).into());
    };
    if !vm.space.classes.is_child_of(pawn_cls, pawn_base) {
        return Err(bad_sync(WHAT, format!("{} is not an {PAWN_CLASS}", ow_attr::eval::class_path(&vm.space, pawn))));
    }

    let validate_struct = |o: ObjRef, name: &str| -> Result<(PropId, StructId), VmError> {
        let cls = vm.space.heap.get(o)?.class;
        let p = vm
            .space
            .prop(cls, name)
            .ok_or_else(|| bad_sync(WHAT, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
        let decl = vm
            .space
            .classes
            .decl(p)
            .ok_or_else(|| bad_sync(WHAT, format!("{name} has no declaration")))?;
        if decl.array_dim != 1 {
            return Err(bad_sync(WHAT, format!("{name} is not a scalar struct")));
        }
        let PropKind::Struct(sid) = decl.kind else {
            return Err(bad_sync(WHAT, format!("{name} is not declared as a struct")));
        };
        if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
            return Err(NotYet::not_read(format!("{WHAT}: {name} was skipped when decoded"), RECORD).into());
        }
        Ok((p, sid))
    };

    let (p_loc, loc_ty) = validate_struct(pawn, "Location")?;
    let (p_rot, rot_ty) = validate_struct(pawn, "Rotation")?;
    let opt_vel = if has_prop(&vm.space, pawn, "Velocity") {
        let (p_vel, vel_ty) = validate_struct(pawn, "Velocity")?;
        Some((p_vel, make_vector_value(&vm.space, vel_ty, vel, WHAT)?))
    } else {
        None
    };
    let opt_ctrl_rot = if let Some(ctrl) = controller
        && vm.space.heap.get(ctrl).is_ok_and(|o| !o.destroyed)
        && has_prop(&vm.space, ctrl, "Rotation")
    {
        check_resident_read_only(vm, ctrl, WHAT)?;
        let (p_crot, crot_ty) = validate_struct(ctrl, "Rotation")?;
        Some((ctrl, p_crot, make_rotator_value(&vm.space, crot_ty, rot, WHAT)?))
    } else {
        None
    };

    let loc_val = make_vector_value(&vm.space, loc_ty, loc, WHAT)?;
    let rot_val = make_rotator_value(&vm.space, rot_ty, rot, WHAT)?;

    // Dry-run every write before committing any slot.
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(p_loc), &[], &loc_val)?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(p_rot), &[], &rot_val)?;
    if let Some((p_vel, ref vel_val)) = opt_vel {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(p_vel), &[], vel_val)?;
    }
    if let Some((ctrl, p_crot, ref crot_val)) = opt_ctrl_rot {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, ctrl, PropAddr::scalar(p_crot), &[], crot_val)?;
    }

    // Commit writes.
    vm.space.write(pawn, PropAddr::scalar(p_loc), loc_val)?;
    vm.space.write(pawn, PropAddr::scalar(p_rot), rot_val)?;
    if let Some((p_vel, vel_val)) = opt_vel {
        vm.space.write(pawn, PropAddr::scalar(p_vel), vel_val)?;
    }
    if let Some((ctrl, p_crot, crot_val)) = opt_ctrl_rot {
        vm.space.write(ctrl, PropAddr::scalar(p_crot), crot_val)?;
    }
    Ok(())
}

/// Host heuristic recognizing friendly Sanctuary NPC / citizen actor paths or archetypes that must never be
/// treated as hostile Phaselock targets (host stand-in, UNVERIFIED in the running game).
pub(crate) fn is_friendly_npc_hint(path: &str, archetype: Option<&str>) -> bool {
    const FRIENDLY_TOKENS: &[&str] = &[
        "friendly",
        "citizen",
        "npc_",
        "_npc",
        "marcus",
        "roland",
        "moxxi",
        "scooter",
        "tannis",
        "drzed",
        "dr_zed",
        "doctorzed",
        "lilith",
        "mordecai",
        "brick",
        "claptrap",
        "crazyearl",
        "crazy_earl",
        "michaelmamaril",
        "crimsonraider",
        "sanctuary_citizen",
        "shopkeeper",
    ];
    let lower_path = path.to_ascii_lowercase();
    let lower_arch = archetype.unwrap_or("").to_ascii_lowercase();
    FRIENDLY_TOKENS
        .iter()
        .any(|tok| lower_path.contains(tok) || lower_arch.contains(tok))
}

/// Read-only hostility check for Phaselock target filtering (host stand-in, UNVERIFIED in the running game):
/// returns `true` only for hostile enemy pawns, strictly excluding friendly/neutral allegiances, same-allegiance
/// allies, and known friendly Sanctuary NPC archetypes.
fn is_hostile_pawn_to_player(
    vm: &Vm,
    player_pawn: Option<ObjRef>,
    candidate: ObjRef,
    actor: &PawnActor,
) -> bool {
    if Some(candidate) == player_pawn {
        return false;
    }
    if is_friendly_npc_hint(&actor.path, actor.archetype.as_deref()) {
        return false;
    }
    if has_prop(&vm.space, candidate, "Allegiance") {
        let Some(cand_alleg) = read_scalar_object(&vm.space, candidate, "Allegiance") else {
            // Pawn declares Allegiance but holds None -> Neutral per NATIVE_IS_FRIENDLY.md §3 (fail closed).
            return false;
        };
        let player_alleg = player_pawn.and_then(|p| read_scalar_object(&vm.space, p, "Allegiance"));
        if player_alleg == Some(cand_alleg) {
            let self_opinion = read_scalar_int_or_float(&vm.space, cand_alleg, "SelfOpinion").unwrap_or(2);
            return self_opinion == 0;
        }
        let alleg_label = object_label(vm, cand_alleg).to_ascii_lowercase();
        if alleg_label.contains("friendly")
            || alleg_label.contains("player")
            || alleg_label.contains("citizen")
            || alleg_label.contains("neutral")
            || alleg_label.contains("sanctuary")
            || alleg_label.contains("allied")
            || alleg_label.contains("npc")
        {
            return false;
        }
        if let Some(default_op) = read_scalar_int_or_float(&vm.space, cand_alleg, "DefaultOpinion") {
            return default_op == 0;
        }
        // Declared Allegiance whose DefaultOpinion is unreadable: fail closed unless explicitly hostile-named.
        return alleg_label.contains("enemy") || alleg_label.contains("bandit") || alleg_label.contains("hostile");
    }
    PawnRole::classify(&actor.class, actor.archetype.as_deref()) == PawnRole::Enemy
}

fn object_path_and_archetype(vm: &Vm, o: ObjRef) -> Result<(String, Option<String>), VmError> {
    let object = vm.space.heap.get(o)?;
    Ok(match object.origin {
        Origin::Export { package, index } | Origin::Resource { package, index } => {
            let pkg = vm.defs.packages().get(package);
            let path = format!("{}.{}", pkg.name, pkg.path_of(index).unwrap_or_default());
            let archetype = pkg
                .object(index)
                .ok()
                .map(|e| e.archetype)
                .filter(|&a| a != 0)
                .and_then(|a| pkg.path_of(a).ok());
            (path, archetype)
        }
        _ => (vm.space.names.text(object.name).into_owned(), None),
    })
}

fn object_label(vm: &Vm, o: ObjRef) -> String {
    object_path_and_archetype(vm, o)
        .map(|(p, _)| p)
        .unwrap_or_else(|_| format!("{o:?}"))
}

fn pawn_actor_of(vm: &Vm, o: ObjRef) -> Result<Result<PawnActor, String>, VmError> {
    let (path, archetype) = object_path_and_archetype(vm, o)?;
    let (location, rotation) = match read_transform(&vm.space, o) {
        Ok(t) => t,
        Err(why) => return Ok(Err(format!("{path}: {why}"))),
    };
    Ok(Ok(PawnActor {
        path,
        class: ow_attr::eval::class_path(&vm.space, o),
        archetype,
        location,
        rotation,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_vm::api::StubPolicy;

    fn synthetic_vm(parity: ParityMode) -> Vm {
        Vm::new(
            ObjectSpace::new(),
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            parity,
        )
        .with_stub_policy(StubPolicy::refuse_all())
    }

    #[test]
    fn reference_vm_receives_zero_off_mode_services_and_rejects_golden_key_sync() {
        let mut vm = synthetic_vm(ParityMode::Reference);
        let report = install_first_hour_off_mode_services(&mut vm, 5);
        assert_eq!(report.installed_count, 0);
        assert_eq!(report.already_installed_count, 0);
        assert_eq!(report.total_services, 0);
        assert!(report.installed.is_empty());
        assert!(report.errors.is_empty());
        assert!(vm.log.is_empty());
        assert!(vm.service::<ow_vm::api::GoldenKeyBalance>().is_none());
        assert!(!sync_golden_key_balance(&vm, 9));
        assert_eq!(read_golden_key_balance(&vm), None);
    }

    #[test]
    fn off_vm_install_is_complete_idempotent_and_syncs_golden_keys() {
        let mut vm = synthetic_vm(ParityMode::Off);
        let first = install_first_hour_off_mode_services(&mut vm, 3);
        assert!(first.errors.is_empty(), "unexpected errors: {:?}", first.errors);
        assert_eq!(first.installed_count, first.total_services);
        assert!(first.installed_count >= 30);
        assert_eq!(first.already_installed_count, 0);
        assert_eq!(read_golden_key_balance(&vm), Some(3));

        // Repeat installation is 100% idempotent with zero new installs or errors.
        let second = install_first_hour_off_mode_services(&mut vm, 99);
        assert!(second.errors.is_empty(), "unexpected errors: {:?}", second.errors);
        assert_eq!(second.installed_count, 0);
        assert_eq!(second.already_installed_count, first.total_services);
        // Existing balance is preserved across idempotent re-install; explicit sync updates it cleanly.
        assert_eq!(read_golden_key_balance(&vm), Some(3));
        assert!(sync_golden_key_balance(&vm, 12));
        assert_eq!(read_golden_key_balance(&vm), Some(12));
        assert!(sync_golden_key_balance(&vm, u32::MAX));
        assert_eq!(read_golden_key_balance(&vm), Some(i32::MAX as u32));
    }
}
