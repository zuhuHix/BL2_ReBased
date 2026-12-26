//! Wave 30B pure-CPU end-to-end tests verifying live wiring of all opt-in `ParityMode::Off`
//! core VM services (`#1457` ow-vm/ow-world, `#1467` ow-combat, `#1468` ow-inventory,
//! `#1469` ow-mission, `#1450` ow-behavior/ow-skills) into `play/world_sync.rs`.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). Zero GPU (`wgpu`) dependency.
//! All `ParityMode::Off` fallback rules exercised here are **UNVERIFIED** in the running game.
//!
//! AI-assisted (Antigravity / swarm worker w30-core-vm-off).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::{NotYet, ParityMode};
use ow_defs::DefStore;
use ow_host::movement::collide::CollisionWorld;
use ow_host::nav::NavMap;
use ow_host::play::world_sync::{
    DEFAULT_INITIAL_GOLDEN_KEYS, GameplayStep, GameplayStepCmd, GameplayStepRequest, GameplayWorld,
    GameplayWorldLink, install_first_hour_off_mode_services, read_golden_key_balance,
    sync_golden_key_balance,
};
use ow_host::weapon::Gun;
use ow_host::world::LoadSummary;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{InterfaceAsking, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_world::world::{BalanceState, World};

fn synthetic_vm(parity: ParityMode) -> Vm {
    Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        parity,
    )
    .with_stub_policy(StubPolicy::refuse_all())
}

fn synthetic_balance() -> BalanceSnapshot {
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .expect("valid synthetic balance snapshot")
}

fn synthetic_world(parity: ParityMode) -> World {
    let mut vm = synthetic_vm(parity);
    let obj_cls = def_class(&mut vm, "Core.Object", None, &[]);
    let _actor_cls = def_class(&mut vm, "Engine.Actor", Some(obj_cls), &[]);
    World::new(vm, BalanceState::new(synthetic_balance()), &[])
        .expect("synthetic world builds")
}

fn step_req(step: u64) -> GameplayStepRequest {
    let mut req = GameplayStepRequest::default();
    req.step = step;
    req.dt = 0.0;
    req
}

fn synthetic_gun() -> Gun {
    Gun::new(Err(NotYet::not_read(
        "synthetic wave30 test gun",
        "wave30_core_off_services_live_e2e.rs",
    )))
}

fn def_class(
    vm: &mut Vm,
    path: &str,
    base: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls: Vec<PropertyDecl> = props
        .iter()
        .map(|(name, kind)| PropertyDecl::new(vm.space.names.intern(name), kind.clone()))
        .collect();
    vm.space
        .classes
        .define(path, base, decls)
        .expect("define synthetic class")
}

#[test]
fn reference_mode_receives_zero_services_and_preserves_strict_not_yet() {
    let mut vm = synthetic_vm(ParityMode::Reference);
    let report = install_first_hour_off_mode_services(&mut vm, 5);
    assert_eq!(report.installed_count, 0);
    assert_eq!(report.already_installed_count, 0);
    assert_eq!(report.total_services, 0);
    assert!(report.installed.is_empty());
    assert!(report.already_installed.is_empty());
    assert!(report.errors.is_empty());
    assert!(vm.log.is_empty(), "Reference VM must receive zero log mutations");

    // Verify ZERO opt-in Off services exist across every core crate.
    assert!(vm.service::<ow_vm::api::GoldenKeyBalance>().is_none());
    assert!(vm.service::<ow_vm::path_name::UnouteredPathNameFallback>().is_none());
    assert!(vm.service::<ow_vm::api::ReadOnlyInterfaceFallback>().is_none());
    assert!(vm.service::<ow_world::actors::NetworkPcDestroyDetach>().is_none());
    assert!(vm.service::<ow_world::actors::HeadlessDestroyPresentation>().is_none());
    assert!(vm.service::<ow_combat::shield_depleted::HeadlessLostShieldAnim>().is_none());
    assert!(vm.service::<ow_combat::shield_depleted::ShieldPenetrationRollHookOff>().is_none());
    assert!(vm.service::<ow_combat::shield_depleted::OffShieldSkillEventHook>().is_none());
    assert!(vm.service::<ow_combat::phaselock_target::HeadlessSocketTargetFallback>().is_none());
    assert!(vm.service::<ow_combat::l13_injured_tail::HeadlessOverlayDurationFallback>().is_none());
    assert!(vm.service::<ow_combat::xp::HeadlessXpPlayerCountClamp>().is_none());
    assert!(vm.service::<ow_inventory::pickup::PickupFallbackPolicy>().is_none());
    assert!(vm.service::<ow_inventory::hud_harness::HudHarnessFallbackPolicy>().is_none());
    assert!(vm.service::<ow_inventory::attach_mesh::AttachMeshFallbackPolicy>().is_none());
    assert!(vm.service::<ow_inventory::equip::EquipFallbackPolicy>().is_none());
    assert!(vm.service::<ow_inventory::globals::GlobalsFallbackPolicy>().is_none());
    assert!(vm.service::<ow_mission::bridge::OptionalRewardsFallbackOff>().is_none());
    assert!(vm.service::<ow_mission::bridge::BehaviorFallbackOff>().is_none());
    assert!(vm.service::<ow_mission::bridge::MissionListFallbackOff>().is_none());
    assert!(vm.service::<ow_mission::dialog::DialogAncestorMatchOff>().is_none());
    assert!(vm.service::<ow_mission::interactive::InteractiveFallbackOff>().is_none());
    assert!(vm.service::<ow_mission::slice::DummyDamageFallbackOff>().is_none());
    assert!(vm.service::<ow_mission::tracker::UnknownObjectiveSetFallbackOff>().is_none());
    assert!(vm.service::<ow_mission::tracker::kill_credit::KillCreditFallbackOff>().is_none());
    assert!(vm.service::<ow_behavior::registry::UnregisteredBehaviorFallbackOff>().is_none());
    assert!(vm.service::<ow_behavior::kernel::ScalarPayloadFallbackOff>().is_none());
    assert!(vm.service::<ow_skills::tree::PlayerSkillProxyTable>().is_none());

    // Golden key sync/read are strict no-ops in Reference.
    assert!(!sync_golden_key_balance(&vm, 10));
    assert_eq!(read_golden_key_balance(&vm), None);

    // Outerless runtime Object.PathName still strictly refuses with NotYet in Reference.
    let obj_cls = def_class(&mut vm, "Core.Object", None, &[]);
    let runtime_obj = vm.instantiate(obj_cls, "RefObj_0").expect("instantiate");
    let err = ow_vm::path_name::path_name(&vm, runtime_obj).expect_err("Reference must refuse outerless PathName");
    assert!(matches!(err, VmError::NotYet(_)), "expected NotYet, got {err:?}");

    // Mission telemetry getters strictly refuse Reference with VmError::Registration.
    assert!(matches!(
        ow_mission::interactive::interactive_fallback_snapshot(&vm),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        ow_mission::tracker::kill_credit::kill_credit_fallback_snapshot(&vm),
        Err(VmError::Registration { .. })
    ));

    // GameplayWorld::new strictly refuses ParityMode::Reference write-free with NotYet.
    let ref_world = synthetic_world(ParityMode::Reference);
    let gw_err = match GameplayWorld::new(
        ref_world,
        CollisionWorld::new(Vec::new()),
        NavMap::new(Vec::new()),
        synthetic_gun(),
        true,
    ) {
        Ok(_) => panic!("GameplayWorld::new must refuse ParityMode::Reference"),
        Err(e) => e,
    };
    assert!(matches!(gw_err, VmError::NotYet(_)), "expected NotYet, got {gw_err:?}");
}

#[test]
fn off_mode_installs_all_core_services_idempotently_and_tolerates_preinstalled() {
    let mut vm = synthetic_vm(ParityMode::Off);
    let first = install_first_hour_off_mode_services(&mut vm, 7);
    assert!(first.errors.is_empty(), "install errors: {:?}", first.errors);
    assert_eq!(first.installed_count, first.total_services);
    assert_eq!(first.already_installed_count, 0);
    assert!(
        first.total_services >= 36,
        "expected >= 36 core Off services, got {}",
        first.total_services
    );

    // Assert presence of every core service group.
    assert!(vm.service::<ow_vm::api::GoldenKeyBalance>().is_some());
    assert!(vm.service::<ow_vm::path_name::UnouteredPathNameFallback>().is_some());
    assert!(vm.service::<ow_vm::api::ReadOnlyInterfaceFallback>().is_some());
    assert!(vm.service::<ow_world::actors::NetworkPcDestroyDetach>().is_some());
    assert!(vm.service::<ow_world::actors::HeadlessDestroyPresentation>().is_some());
    assert!(vm.service::<ow_combat::shield_depleted::HeadlessLostShieldAnim>().is_some());
    assert!(vm.service::<ow_combat::shield_depleted::ShieldPenetrationRollHookOff>().is_some());
    assert!(vm.service::<ow_combat::shield_depleted::OffShieldSkillEventHook>().is_some());
    assert!(vm.service::<ow_combat::phaselock_target::HeadlessSocketTargetFallback>().is_some());
    assert!(vm.service::<ow_combat::l13_injured_tail::HeadlessOverlayDurationFallback>().is_some());
    assert!(vm.service::<ow_combat::xp::HeadlessXpPlayerCountClamp>().is_some());
    assert!(vm.service::<ow_combat::bleed_natives::HeadlessDyingScream>().is_some());
    assert!(vm.service::<ow_combat::dialog_templates::HeadlessTemplateDialogChatter>().is_some());
    assert!(vm.service::<ow_combat::recent_damage::HeadlessRecentDamageHudNoOp>().is_some());
    assert!(vm.service::<ow_combat::second_wind::HeadlessSecondWindPresentationNoOp>().is_some());
    assert!(vm.service::<ow_combat::status_effects::HeadlessStatusEffectPresentation>().is_some());
    assert!(vm.service::<ow_combat::l5_pickup_spawn::HeadlessWeaponPresentationNoOp>().is_some());
    assert!(vm.service::<ow_inventory::pickup::PickupFallbackPolicy>().is_some());
    assert!(vm.service::<ow_inventory::hud_harness::HudHarnessFallbackPolicy>().is_some());
    assert!(vm.service::<ow_inventory::attach_mesh::AttachMeshFallbackPolicy>().is_some());
    assert!(vm.service::<ow_inventory::attach_mesh::OwnerNoSeeHeadlessPolicy>().is_some());
    assert!(vm.service::<ow_inventory::equip::EquipFallbackPolicy>().is_some());
    assert!(vm.service::<ow_inventory::globals::GlobalsFallbackPolicy>().is_some());
    assert!(vm.service::<ow_inventory::anim_tree::AnimTreeFallbackPolicy>().is_some());
    assert!(vm.service::<ow_inventory::gestalt::GestaltFallbackPolicy>().is_some());
    assert!(vm.service::<ow_mission::bridge::OptionalRewardsFallbackOff>().is_some());
    assert!(vm.service::<ow_mission::bridge::BehaviorFallbackOff>().is_some());
    assert!(vm.service::<ow_mission::bridge::MissionListFallbackOff>().is_some());
    assert!(vm.service::<ow_mission::bridge::BoundedBalanceRefreshOff>().is_some());
    assert!(vm.service::<ow_mission::dialog::DialogAncestorMatchOff>().is_some());
    assert!(vm.service::<ow_mission::interactive::InteractiveFallbackOff>().is_some());
    assert!(vm.service::<ow_mission::slice::DummyDamageFallbackOff>().is_some());
    assert!(vm.service::<ow_mission::tracker::UnknownObjectiveSetFallbackOff>().is_some());
    assert!(vm.service::<ow_mission::tracker::kill_credit::KillCreditFallbackOff>().is_some());
    assert!(vm.service::<ow_behavior::registry::UnregisteredBehaviorFallbackOff>().is_some());
    assert!(vm.service::<ow_behavior::kernel::ScalarPayloadFallbackOff>().is_some());
    assert!(vm.service::<ow_skills::tree::PlayerSkillProxyTable>().is_some());

    // Repeat call is 100% idempotent with zero new installs and zero errors.
    let second = install_first_hour_off_mode_services(&mut vm, 99);
    assert!(second.errors.is_empty(), "repeat install errors: {:?}", second.errors);
    assert_eq!(second.installed_count, 0);
    assert_eq!(second.already_installed_count, first.total_services);
    assert_eq!(read_golden_key_balance(&vm), Some(7));

    // Pre-installed subset is tolerated cleanly and only missing services are added.
    let mut partial_vm = synthetic_vm(ParityMode::Off);
    ow_vm::api::enable_golden_key_balance(&mut partial_vm, 4).expect("preinstall golden keys");
    ow_inventory::pickup::enable_pickup_fallback(&mut partial_vm).expect("preinstall pickup");
    ow_mission::tracker::kill_credit::enable_kill_credit_fallback_off(&mut partial_vm)
        .expect("preinstall kill credit");

    let partial = install_first_hour_off_mode_services(&mut partial_vm, 99);
    assert!(partial.errors.is_empty(), "partial install errors: {:?}", partial.errors);
    assert_eq!(partial.already_installed_count, 3);
    assert_eq!(partial.installed_count, partial.total_services - 3);
    assert_eq!(
        read_golden_key_balance(&partial_vm),
        Some(4),
        "pre-installed GoldenKeyBalance must be preserved"
    );
}

#[test]
fn off_mode_unlocks_vm_golden_keys_path_name_and_read_only_interface_queries() {
    // 1. Default unconfigured Off VM strictly refuses Golden Keys, outerless PathName, and unresolved interface.
    let mut strict_vm = synthetic_vm(ParityMode::Off);
    let obj_cls = def_class(&mut strict_vm, "Core.Object", None, &[]);
    let pri_obj = strict_vm.instantiate(obj_cls, "PRI_0").expect("instantiate PRI");
    let strict_keys_err = strict_vm
        .currency_on_hand(pri_obj, 3)
        .expect_err("default Off without GoldenKeyBalance must refuse form == 3");
    assert!(
        matches!(strict_keys_err, AttrError::NotYet(_)),
        "expected AttrError::NotYet, got {strict_keys_err:?}"
    );
    let strict_path_err = ow_vm::path_name::path_name(&strict_vm, pri_obj)
        .expect_err("default Off without UnouteredPathNameFallback must refuse outerless object");
    assert!(
        matches!(strict_path_err, VmError::NotYet(_)),
        "expected NotYet, got {strict_path_err:?}"
    );

    let iface_cls = def_class(&mut strict_vm, "Engine.ITestMarker", Some(obj_cls), &[]);
    let base_cls = def_class(&mut strict_vm, "Engine.TestBase", Some(obj_cls), &[]);
    let sub_cls = def_class(&mut strict_vm, "Engine.TestSub", Some(base_cls), &[]);
    let holder = strict_vm.instantiate(sub_cls, "SubHolder_0").expect("instantiate sub holder");
    strict_vm
        .register_read_only_interface_rule(
            base_cls,
            Rc::new(move |_vm, _asking, this, q_iface| {
                Ok(if q_iface == iface_cls { Some(this) } else { None })
            }),
        )
        .expect("register base read-only rule");
    strict_vm
        .register_interface_rule(sub_cls, Rc::new(|_vm, _this, _iface| Ok(None)))
        .expect("register sub non-read-only rule");
    let mut asking = InterfaceAsking::default();
    let strict_qi_err = strict_vm
        .query_interface_read_only(&mut asking, holder, iface_cls)
        .expect_err("default Off without ReadOnlyInterfaceFallback must refuse non-RO subclass rule");
    assert!(
        matches!(strict_qi_err, VmError::NotYet(_)),
        "expected NotYet, got {strict_qi_err:?}"
    );

    // 2. Installing Wave 30B First-Hour Off services unlocks all three cleanly!
    let report = install_first_hour_off_mode_services(&mut strict_vm, 5);
    assert!(report.errors.is_empty());

    // Golden Keys read + write + live sync + overflow clamp + borrow safety.
    assert_eq!(strict_vm.currency_on_hand(pri_obj, 3).expect("read golden keys"), 5);
    assert!(sync_golden_key_balance(&strict_vm, 23));
    assert_eq!(strict_vm.currency_on_hand(pri_obj, 3).expect("read synced keys"), 23);
    strict_vm
        .set_currency_on_hand(pri_obj, 3, 14)
        .expect("set golden keys via AttrWorld");
    assert_eq!(read_golden_key_balance(&strict_vm), Some(14));
    assert!(sync_golden_key_balance(&strict_vm, u32::MAX));
    assert_eq!(read_golden_key_balance(&strict_vm), Some(i32::MAX as u32));

    // Borrow-conflict safety: holding an active borrow returns false cleanly instead of panicking.
    {
        let cell = strict_vm
            .service::<ow_vm::api::GoldenKeyBalance>()
            .expect("service installed");
        let _guard = cell.borrow();
        assert!(!sync_golden_key_balance(&strict_vm, 9));
    }
    assert!(sync_golden_key_balance(&strict_vm, 9));
    assert_eq!(read_golden_key_balance(&strict_vm), Some(9));

    // Outerless PathName resolves cleanly to object name.
    assert_eq!(
        ow_vm::path_name::path_name(&strict_vm, pri_obj).expect("outerless path_name unlocked"),
        "PRI_0"
    );

    // Read-only interface fallback walks cleanly to nearest read-only ancestor rule.
    let mut asking2 = InterfaceAsking::default();
    assert_eq!(
        strict_vm
            .query_interface_read_only(&mut asking2, holder, iface_cls)
            .expect("read-only interface fallback unlocked"),
        Some(holder)
    );
}

#[test]
fn off_mode_unlocks_combat_inventory_and_mission_fallbacks_without_panics() {
    let mut vm = synthetic_vm(ParityMode::Off);
    let obj_cls = def_class(&mut vm, "Core.Object", None, &[]);
    let actor_cls = def_class(&mut vm, "Engine.Actor", Some(obj_cls), &[]);
    let ctrl_cls = def_class(&mut vm, "Engine.Controller", Some(actor_cls), &[]);
    let pc_cls = def_class(&mut vm, "Engine.PlayerController", Some(ctrl_cls), &[]);
    let wpc_cls = def_class(
        &mut vm,
        "WillowGame.WillowPlayerController",
        Some(pc_cls),
        &[("PercentChanceInstigatedBulletDmgIgnoresShields", PropKind::Float)],
    );
    let dmg_src_cls = def_class(&mut vm, "WillowGame.WillowDamageSource", Some(obj_cls), &[]);
    let bullet_cls = def_class(&mut vm, "WillowGame.WillowDmgSource_Bullet", Some(dmg_src_cls), &[]);
    let pickup_cls = def_class(&mut vm, "WillowGame.WillowPickup", Some(actor_cls), &[]);

    let wpc = vm.instantiate(wpc_cls, "MayaPC_0").expect("instantiate wpc");
    let p_chance = vm
        .space
        .prop(wpc_cls, "PercentChanceInstigatedBulletDmgIgnoresShields")
        .expect("chance prop");
    vm.space
        .write(wpc, PropAddr::scalar(p_chance), Value::Float(75.0))
        .expect("write chance");
    let pickup = vm.instantiate(pickup_cls, "Pickup_0").expect("instantiate pickup");
    let non_actor = vm.instantiate(obj_cls, "NonActorCauser_0").expect("instantiate non-actor");

    // Enable hud targeting harness so register_pickup actually checks HudHarnessFallbackPolicy.
    ow_inventory::hud_harness::enable_hud_targeting_harness(&mut vm)
        .expect("enable hud targeting harness");

    // Before installing Wave 30B services: strict Off refuses combat penetration roll, HUD pickup
    // registration without globals, and non-Actor kill credit classification.
    assert!(matches!(
        ow_combat::shield_depleted::should_penetrate_shields(&vm, Some(bullet_cls), Some(wpc)),
        Err(VmError::NotYet(_))
    ));
    assert!(matches!(
        ow_inventory::hud_harness::register_pickup(&mut vm, pickup),
        Err(VmError::NotYet(_))
    ));
    assert!(matches!(
        ow_mission::tracker::kill_credit::classify_damage_causer(&vm, &Value::None, Some(non_actor)),
        Err(VmError::NotYet(_))
    ));

    // Install all First-Hour Off services.
    let report = install_first_hour_off_mode_services(&mut vm, 2);
    assert!(report.errors.is_empty(), "unexpected errors: {:?}", report.errors);

    // 1. ow-combat (#1467): ShieldPenetrationRollHookOff resolves mid-range penetration deterministically.
    assert_eq!(
        ow_combat::shield_depleted::should_penetrate_shields(&vm, Some(bullet_cls), Some(wpc))
            .expect("penetration roll unlocked at 75%"),
        true
    );
    vm.space
        .write(wpc, PropAddr::scalar(p_chance), Value::Float(25.0))
        .expect("write 25% chance");
    assert_eq!(
        ow_combat::shield_depleted::should_penetrate_shields(&vm, Some(bullet_cls), Some(wpc))
            .expect("penetration roll unlocked at 25%"),
        false
    );

    // 2. ow-inventory (#1468): HudHarnessFallbackPolicy turns missing-globals register_pickup into Ok(()).
    ow_inventory::hud_harness::register_pickup(&mut vm, pickup)
        .expect("HUD harness fallback allows register_pickup without globals");

    // 3. ow-mission (#1469): KillCreditFallbackOff maps non-Actor DamageCauser to UNKNOWN and records telemetry.
    let causer_type = ow_mission::tracker::kill_credit::classify_damage_causer(
        &vm,
        &Value::None,
        Some(non_actor),
    )
    .expect("kill credit fallback unlocked");
    assert_eq!(
        causer_type,
        ow_mission::tracker::kill_credit::damage_causer_type::UNKNOWN
    );
    let kc_snap = ow_mission::tracker::kill_credit::kill_credit_fallback_snapshot(&vm)
        .expect("kill credit snapshot")
        .expect("kill credit telemetry present");
    assert_eq!(kc_snap.total_events, 1);

    // Every mission telemetry sink is initialized and readable without panicking.
    assert!(ow_mission::bridge::optional_rewards_telemetry_snapshot(&vm).expect("opt rewards").is_some());
    assert!(ow_mission::bridge::behavior_fallback_telemetry_snapshot(&vm).expect("behavior").is_some());
    assert!(ow_mission::bridge::mission_list_fallback_telemetry_snapshot(&vm).expect("mission list").is_some());
    assert!(ow_mission::bridge::balance_refresh_telemetry_snapshot(&vm).expect("balance refresh").is_some());
    assert!(ow_mission::dialog::dialog_ancestor_match_snapshot(&vm).expect("dialog").is_some());
    assert!(ow_mission::interactive::interactive_fallback_snapshot(&vm).expect("interactive").is_some());
    assert!(ow_mission::slice::dummy_damage_fallback_snapshot(&vm).expect("dummy damage").is_some());

    // 4. ow-behavior & ow-skills (#1450): enabled flags are live.
    assert!(
        vm.service::<ow_behavior::registry::UnregisteredBehaviorFallbackOff>()
            .expect("unregistered behavior fallback")
            .borrow()
            .is_enabled()
    );
    assert!(
        vm.service::<ow_behavior::kernel::ScalarPayloadFallbackOff>()
            .expect("scalar payload fallback")
            .borrow()
            .is_enabled()
    );
    assert!(
        vm.service::<ow_skills::tree::PlayerSkillProxyTable>()
            .expect("player skill proxy table")
            .borrow()
            .is_enabled()
    );
}

#[test]
fn gameplay_world_bringup_and_threaded_link_wire_off_services_and_sync_golden_keys() {
    let mut world = synthetic_world(ParityMode::Off);
    let obj_cls = world
        .vm
        .space
        .classes
        .by_path("Core.Object")
        .expect("Core.Object defined");
    let pri_obj = world.vm.instantiate(obj_cls, "LivePRI_0").expect("instantiate PRI");
    let mut gw = GameplayWorld::new(
        world,
        CollisionWorld::new(Vec::new()),
        NavMap::new(Vec::new()),
        synthetic_gun(),
        true,
    )
    .expect("GameplayWorld::new in Off succeeds");

    // Live bring-up installed all Off-mode core services automatically with default Golden Keys.
    assert_eq!(gw.golden_key_balance(), Some(DEFAULT_INITIAL_GOLDEN_KEYS));
    assert!(gw.world().vm.service::<ow_vm::path_name::UnouteredPathNameFallback>().is_some());
    assert!(gw.world().vm.service::<ow_vm::api::ReadOnlyInterfaceFallback>().is_some());
    assert!(gw.world().vm.service::<ow_world::actors::NetworkPcDestroyDetach>().is_some());
    assert!(gw.world().vm.service::<ow_combat::shield_depleted::HeadlessLostShieldAnim>().is_some());
    assert!(gw.world().vm.service::<ow_inventory::pickup::PickupFallbackPolicy>().is_some());
    assert!(gw.world().vm.service::<ow_mission::bridge::OptionalRewardsFallbackOff>().is_some());
    assert!(gw.world().vm.service::<ow_mission::tracker::kill_credit::KillCreditFallbackOff>().is_some());

    // Direct sync updates live AttrWorld Golden Key reads immediately.
    assert!(gw.sync_golden_keys(42));
    assert_eq!(gw.golden_key_balance(), Some(42));
    assert_eq!(
        gw.world_mut()
            .vm
            .currency_on_hand(pri_obj, 3)
            .expect("AttrWorld reads live synced GoldenKeyBalance"),
        42
    );

    // Queued GameplayStepCmd::SetGoldenKeys executes deterministically on the next step.
    let reply = gw.step_gameplay_with_commands(
        &step_req(1),
        &[GameplayStepCmd::SetGoldenKeys { count: 17 }],
    );
    assert!(
        !reply
            .diagnostics
            .iter()
            .any(|d| d.subsystem == "off_services_install"),
        "expected zero off_services_install diagnostics, got {:?}",
        reply.diagnostics
    );
    assert_eq!(gw.golden_key_balance(), Some(17));
    assert_eq!(
        gw.world_mut()
            .vm
            .currency_on_hand(pri_obj, 3)
            .expect("AttrWorld reflects SetGoldenKeys command"),
        17
    );

    // Threaded GameplayWorldLink accepts sync_golden_keys + SetGoldenKeys across the Send channel cleanly.
    let (mut link, _summary) = GameplayWorldLink::spawn(Box::new(move || {
        let world = synthetic_world(ParityMode::Off);
        let gw = GameplayWorld::new(
            world,
            CollisionWorld::new(Vec::new()),
            NavMap::new(Vec::new()),
            synthetic_gun(),
            true,
        )
        .map_err(|e| e.to_string())?;
        Ok((gw, LoadSummary::default()))
    }))
    .expect("spawn GameplayWorldLink");

    link.sync_golden_keys(11);
    link.queue_command(GameplayStepCmd::SetGoldenKeys { count: 19 });
    let link_reply = link.step_gameplay(&step_req(1));
    assert!(
        !link_reply
            .diagnostics
            .iter()
            .any(|d| d.subsystem == "off_services_install"),
        "threaded bring-up had off_services_install errors: {:?}",
        link_reply.diagnostics
    );
    assert!(link.is_alive());
    link.shutdown();
    assert!(!link.is_alive());
}
