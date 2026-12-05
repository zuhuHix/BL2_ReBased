//! Synthetic unit tests for `Actor.Destroy`'s engine notification, `GearboxMind` destroy tail, and L3/L5 class
//! coverage (`docs/verification/NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md`, decision `2026-12-05-07`).
//! Invented classes and objects only (AGENTS.md rule 9).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::PARTIAL_WRITES_PREFIX;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;
use crate::query::WorldQuery;

fn reg_class(
    space: &mut ObjectSpace,
    path: &str,
    super_class: Option<ClassId>,
    props: Vec<(&str, PropKind, i32)>,
) -> ClassId {
    let decls = props
        .into_iter()
        .map(|(name, kind, dim)| {
            let mut d = PropertyDecl::new(space.names.intern(name), kind);
            d.array_dim = dim;
            d
        })
        .collect();
    space.classes.define(path, super_class, decls).unwrap()
}

fn reg_struct(space: &mut ObjectSpace, path: &str, fields: Vec<(&str, PropKind)>) -> StructId {
    let decls = fields
        .into_iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

struct Fx {
    vm: Vm,
    object_c: ClassId,
    actor_c: ClassId,
    willow_ai_pawn_c: ClassId,
    willow_player_pawn_c: ClassId,
    player_controller_c: ClassId,
    gearbox_mind_c: ClassId,
    willow_mind_c: ClassId,
    weapon_c: ClassId,
    inventory_c: ClassId,
    pickup_c: ClassId,
    projectile_c: ClassId,
    interaction_proxy_c: ClassId,
    pawn_interaction_proxy_c: ClassId,
    pool_mgr_c: ClassId,
    rule_engine_c: ClassId,
    willow_globals_c: ClassId,
    effects_coord_c: ClassId,
    willow_pop_master_c: ClassId,
    gfx_mgr_c: ClassId,
    targetable_list_c: ClassId,
    vehicle_slot_s: StructId,
    multimap_s: StructId,
    world_info: ObjRef,
}

impl Fx {
    fn new(parity: ParityMode) -> Self {
        let mut space = ObjectSpace::new();
        let object_c = reg_class(&mut space, "Core.Object", None, vec![]);
        let obj = PropKind::Object { class: object_c };
        let objs = PropKind::Array(Box::new(obj.clone()));

        // Interfaces modeled in the hand-built ObjectSpace via inheritance so ClassTable::is_child_of tests them.
        let i_targetable_c = reg_class(&mut space, "Engine.ITargetable", Some(object_c), vec![]);
        let i_gfx_movie_c = reg_class(&mut space, "GearboxFramework.IGFxActorMovie", Some(object_c), vec![]);

        let actor_props = |obj: &PropKind, objs: &PropKind| {
            vec![
                ("bStatic", PropKind::Bool, 1),
                ("bNoDelete", PropKind::Bool, 1),
                ("bPendingDelete", PropKind::Bool, 1),
                ("bDeleteMe", PropKind::Bool, 1),
                ("bNetTemporary", PropKind::Bool, 1),
                ("Role", PropKind::Byte { enum_: None }, 1),
                ("Owner", obj.clone(), 1),
                ("Base", obj.clone(), 1),
                ("Attached", objs.clone(), 1),
                ("Touching", objs.clone(), 1),
                ("GeneratedEvents", objs.clone(), 1),
                ("Components", objs.clone(), 1),
            ]
        };
        let actor_c = reg_class(&mut space, "Engine.Actor", Some(object_c), actor_props(&obj, &objs));

        let world_info_c = reg_class(
            &mut space,
            "Engine.WorldInfo",
            Some(actor_c),
            vec![
                ("ControllerList", obj.clone(), 1),
                ("PawnList", obj.clone(), 1),
            ],
        );

        // Pawn implements ITargetable (modeled in hand-built ObjectSpace by deriving from ITargetable with actor fields).
        let mut pawn_props = actor_props(&obj, &objs);
        pawn_props.push(("NextPawn", obj.clone(), 1));
        pawn_props.push(("Controller", obj.clone(), 1));
        let pawn_c = reg_class(&mut space, "Engine.Pawn", Some(i_targetable_c), pawn_props);
        let willow_pawn_c = reg_class(&mut space, "WillowGame.WillowPawn", Some(pawn_c), vec![]);
        let willow_ai_pawn_c = reg_class(&mut space, "WillowGame.WillowAIPawn", Some(willow_pawn_c), vec![]);

        // WillowPlayerPawn implements IGFxActorMovie (modeled by deriving from IGFxActorMovie with pawn fields).
        let mut player_pawn_props = actor_props(&obj, &objs);
        player_pawn_props.push(("NextPawn", obj.clone(), 1));
        player_pawn_props.push(("Controller", obj.clone(), 1));
        let willow_player_pawn_c =
            reg_class(&mut space, "WillowGame.WillowPlayerPawn", Some(i_gfx_movie_c), player_pawn_props);

        // Controllers (implement neither ITargetable nor IGFxActorMovie).
        let controller_c = reg_class(
            &mut space,
            "Engine.Controller",
            Some(actor_c),
            vec![
                ("NextController", obj.clone(), 1),
                ("Pawn", obj.clone(), 1),
                ("bIsPlayer", PropKind::Bool, 1),
                ("ResourcePoolManager", obj.clone(), 1),
                ("NavigationHandle", obj.clone(), 1),
            ],
        );
        let player_controller_c = reg_class(
            &mut space,
            "Engine.PlayerController",
            Some(controller_c),
            vec![
                ("Player", obj.clone(), 1),
                ("bPendingDestroy", PropKind::Bool, 1),
                ("CheatManager", obj.clone(), 1),
                ("PlayerInput", obj.clone(), 1),
            ],
        );
        let gearbox_mind_c = reg_class(
            &mut space,
            "GearboxFramework.GearboxMind",
            Some(controller_c),
            vec![("MyRuleEngine", obj.clone(), 1)],
        );
        let willow_mind_c = reg_class(
            &mut space,
            "WillowGame.WillowMind",
            Some(gearbox_mind_c),
            vec![("InteractionProxy", obj.clone(), 1)],
        );

        // L3/L5 actor classes (§3 of NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md).
        let inventory_c = reg_class(&mut space, "WillowGame.WillowInventory", Some(actor_c), vec![]);
        let weapon_c = reg_class(&mut space, "WillowGame.WillowWeapon", Some(inventory_c), vec![]);
        let pickup_c = reg_class(&mut space, "WillowGame.WillowPickup", Some(actor_c), vec![]);
        // WillowProjectile implements ITargetable.
        let projectile_c = reg_class(
            &mut space,
            "WillowGame.WillowProjectile",
            Some(i_targetable_c),
            actor_props(&obj, &objs),
        );
        let interaction_proxy_c = reg_class(&mut space, "WillowGame.InteractionProxy", Some(actor_c), vec![]);
        let pawn_interaction_proxy_c =
            reg_class(&mut space, "WillowGame.PawnInteractionProxy", Some(interaction_proxy_c), vec![]);
        let pool_mgr_c = reg_class(&mut space, "GearboxFramework.ResourcePoolManager", Some(actor_c), vec![]);

        // RuleEngine (§2.2).
        let rule_engine_c = reg_class(
            &mut space,
            "GearboxFramework.RuleEngine",
            Some(object_c),
            vec![
                ("RunningRules", objs.clone(), 1),
                ("TheAIFactory", obj.clone(), 1),
                ("CurRuleSet", obj.clone(), 1),
                ("RuleSetStack", objs.clone(), 1),
            ],
        );

        // WillowGlobals + four nullable managers (§1.1).
        let effects_coord_c = reg_class(
            &mut space,
            "WillowGame.WillowEffectCoordinator",
            Some(object_c),
            vec![("Processes", objs.clone(), 1)],
        );
        let vehicle_slot_s = reg_struct(
            &mut space,
            "WillowGame.WillowPopulationMaster.VehicleSpawnStationSlot",
            vec![
                ("PooledVehicles", objs.clone()),
                ("PooledVehicleIndex", PropKind::Int),
            ],
        );
        let pop_master_c = reg_class(
            &mut space,
            "GearboxFramework.PopulationMaster",
            Some(object_c),
            vec![("OpportunityList", objs.clone(), 1)],
        );
        let willow_pop_master_c = reg_class(
            &mut space,
            "WillowGame.WillowPopulationMaster",
            Some(pop_master_c),
            vec![("VehicleSpawnStationSlots", PropKind::Struct(vehicle_slot_s), 2)],
        );
        let gfx_mgr_c = reg_class(
            &mut space,
            "GearboxFramework.GFxMovieManager",
            Some(object_c),
            vec![("MoviePools", objs.clone(), 1)],
        );
        let multimap_s = reg_struct(
            &mut space,
            "Core.Object.MultiMap_Mirror",
            vec![
                ("Elements", objs.clone()),
                ("HashSize", PropKind::Int),
            ],
        );
        let targetable_list_c = reg_class(
            &mut space,
            "Engine.TargetableList",
            Some(object_c),
            vec![
                ("FullTargetableList", objs, 1),
                ("TargetableAllegianceMap", PropKind::Struct(multimap_s), 1),
            ],
        );
        let engine_globals_c = reg_class(
            &mut space,
            "Engine.GearboxEngineGlobals",
            Some(object_c),
            vec![("TheTargetableList", obj.clone(), 1)],
        );
        let gbx_globals_c = reg_class(
            &mut space,
            "GearboxFramework.GearboxGlobals",
            Some(engine_globals_c),
            vec![
                ("ThePopulationMaster", obj.clone(), 1),
                ("TheGFxManager", obj.clone(), 1),
            ],
        );
        let willow_globals_c = reg_class(
            &mut space,
            "WillowGame.WillowGlobals",
            Some(gbx_globals_c),
            vec![("TheEffectsCoordinator", obj, 1)],
        );

        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::standard().unwrap()),
            parity,
        );
        let world_info = vm.instantiate(world_info_c, "WorldInfo_0").unwrap();
        let actors = vm.add_service(Actors::new(actor_c)).unwrap();
        actors.borrow_mut().place_world_info(world_info).unwrap();
        crate::query::install(&mut vm).unwrap();

        Fx {
            vm,
            object_c,
            actor_c,
            willow_ai_pawn_c,
            willow_player_pawn_c,
            player_controller_c,
            gearbox_mind_c,
            willow_mind_c,
            weapon_c,
            inventory_c,
            pickup_c,
            projectile_c,
            interaction_proxy_c,
            pawn_interaction_proxy_c,
            pool_mgr_c,
            rule_engine_c,
            willow_globals_c,
            effects_coord_c,
            willow_pop_master_c,
            gfx_mgr_c,
            targetable_list_c,
            vehicle_slot_s,
            multimap_s,
            world_info,
        }
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        set_field(&mut self.vm.space, o, name, v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        field(&self.vm.space, o, name).unwrap()
    }

    fn place_actor(&mut self, class: ClassId, name: &str) -> ObjRef {
        let a = self.vm.instantiate(class, name).unwrap();
        self.set(a, "Role", Value::Byte(ROLE_AUTHORITY));
        let actors = actors_of(&self.vm).unwrap();
        actors.borrow_mut().place(a).unwrap();
        if let Some(list) = WorldList::of(&self.vm.space, a).unwrap() {
            let head = object(&self.vm.space, self.world_info, list.head()).unwrap();
            self.set(a, list.next(), Value::Object(head));
            self.set(self.world_info, list.head(), Value::Object(Some(a)));
        }
        a
    }

    fn install_globals(&mut self) -> (ObjRef, ObjRef, ObjRef, ObjRef, ObjRef) {
        let wg = self.vm.instantiate(self.willow_globals_c, "WillowGlobals_0").unwrap();
        let ec = self.vm.instantiate(self.effects_coord_c, "EffectsCoord_0").unwrap();
        let pm = self.vm.instantiate(self.willow_pop_master_c, "PopMaster_0").unwrap();
        let gfx = self.vm.instantiate(self.gfx_mgr_c, "GFxMgr_0").unwrap();
        let tl = self.vm.instantiate(self.targetable_list_c, "TargetableList_0").unwrap();
        self.set(wg, "TheEffectsCoordinator", Value::Object(Some(ec)));
        self.set(wg, "ThePopulationMaster", Value::Object(Some(pm)));
        self.set(wg, "TheGFxManager", Value::Object(Some(gfx)));
        self.set(wg, "TheTargetableList", Value::Object(Some(tl)));
        self.vm.service::<WorldQuery>().unwrap().borrow_mut().set_globals(wg);
        (wg, ec, pm, gfx, tl)
    }

    fn item(&mut self, name: &str) -> ObjRef {
        self.vm.instantiate(self.object_c, name).unwrap()
    }
}

#[test]
fn l3_and_l5_actors_destroy_cleanly_when_globals_absent_none_or_empty() {
    let mut fx = Fx::new(ParityMode::Off);
    let loads0 = (fx.vm.defs.load_transitions(), fx.vm.class_code_loads());

    // 1. No WillowGlobals registered -> all L3/L5 actor classes destroy cleanly!
    for (i, (cls, label)) in [
        (fx.willow_mind_c, "Mind_NoGlobals"),
        (fx.willow_ai_pawn_c, "AIPawn_NoGlobals"),
        (fx.weapon_c, "Weapon_0"),
        (fx.inventory_c, "Inv_0"),
        (fx.pickup_c, "Pickup_0"),
        (fx.projectile_c, "Proj_0"),
        (fx.interaction_proxy_c, "Proxy_0"),
        (fx.pawn_interaction_proxy_c, "PawnProxy_0"),
        (fx.pool_mgr_c, "PoolMgr_0"),
        (fx.actor_c, "Actor_0"),
    ]
    .into_iter()
    .enumerate()
    {
        let a = fx.place_actor(cls, &format!("{label}_{i}"));
        assert!(destroy(&mut fx.vm, a).unwrap(), "{label} should destroy");
        assert_eq!(fx.get(a, "bDeleteMe"), Value::Bool(true));
    }
    assert!(list_members(&fx.vm.space, fx.world_info, WorldList::Controllers).unwrap().is_empty());
    assert!(list_members(&fx.vm.space, fx.world_info, WorldList::Pawns).unwrap().is_empty());

    // 2. WillowGlobals present with all 4 managers None -> exact no-op.
    let wg = fx.vm.instantiate(fx.willow_globals_c, "WG_AllNone").unwrap();
    fx.vm.service::<WorldQuery>().unwrap().borrow_mut().set_globals(wg);
    let mind = fx.place_actor(fx.willow_mind_c, "Mind_AllNone");
    assert!(destroy(&mut fx.vm, mind).unwrap());
    assert_eq!(fx.get(mind, "bDeleteMe"), Value::Bool(true));

    // 3. WillowGlobals present with all 4 managers non-None and empty -> exact no-op.
    let _ = fx.install_globals();
    let pawn = fx.place_actor(fx.willow_ai_pawn_c, "Pawn_AllEmpty");
    let mind2 = fx.place_actor(fx.willow_mind_c, "Mind_AllEmpty");
    assert!(destroy(&mut fx.vm, pawn).unwrap());
    assert!(destroy(&mut fx.vm, mind2).unwrap());
    assert_eq!((fx.vm.defs.load_transitions(), fx.vm.class_code_loads()), loads0);
}

#[test]
fn effects_coordinator_and_gfx_manager_follow_hub_ruling_r1() {
    let mut fx = Fx::new(ParityMode::Off);
    let (_wg, ec, _pm, gfx, _tl) = fx.install_globals();
    let proc_entry = fx.item("CoordinatedProc_0");
    let pool_entry = fx.item("GFxPool_0");

    // 1. Non-empty TheEffectsCoordinator.Processes with HeadlessDestroyPresentation OFF -> NotPorted, 0 writes.
    fx.set(ec, "Processes", Value::array(vec![Value::Object(Some(proc_entry))]));
    let mind = fx.place_actor(fx.willow_mind_c, "Mind_EC");
    let w0 = fx.vm.space.heap.committed_writes();
    match destroy(&mut fx.vm, mind).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what, EFFECTS_COORDINATOR_NOT_PORTED);
            assert!(!n.what.starts_with(PARTIAL_WRITES_PREFIX));
        }
        other => panic!("expected NotPorted, got {other:?}"),
    }
    assert_eq!(fx.vm.space.heap.committed_writes(), w0);
    assert_eq!(fx.get(mind, "bPendingDelete"), Value::Bool(false));
    assert_eq!(fx.get(mind, "bDeleteMe"), Value::Bool(false));
    assert!(fx.vm.log.is_empty(), "preflight refusal must not log");

    // 2. Clear Processes; populate TheGFxManager.MoviePools:
    //    - WillowMind (NOT IGFxActorMovie) -> exact no-op, destroys cleanly!
    //    - WillowPlayerPawn (IS IGFxActorMovie) with setting OFF -> NotPorted, 0 writes!
    fx.set(ec, "Processes", Value::array(vec![]));
    fx.set(gfx, "MoviePools", Value::array(vec![Value::Object(Some(pool_entry))]));
    assert!(destroy(&mut fx.vm, mind).unwrap(), "WillowMind is not IGFxActorMovie -> exact no-op");
    assert_eq!(fx.get(mind, "bDeleteMe"), Value::Bool(true));

    let player_pawn = fx.place_actor(fx.willow_player_pawn_c, "PlayerPawn_GFx");
    let w1 = fx.vm.space.heap.committed_writes();
    match destroy(&mut fx.vm, player_pawn).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what, GFX_MANAGER_NOT_PORTED);
        }
        other => panic!("expected NotPorted, got {other:?}"),
    }
    assert_eq!(fx.vm.space.heap.committed_writes(), w1);
    assert_eq!(fx.get(player_pawn, "bPendingDelete"), Value::Bool(false));

    // 3. Enable HeadlessDestroyPresentation -> BOTH non-empty Processes and MoviePools (on IGFxActorMovie) log & skip!
    enable_headless_destroy_presentation(&mut fx.vm).unwrap();
    assert!(matches!(
        enable_headless_destroy_presentation(&mut fx.vm),
        Err(VmError::Registration { .. })
    ));
    assert!(fx.vm.log.iter().any(|l| l == HEADLESS_DESTROY_PRESENTATION_INPUT));

    fx.set(ec, "Processes", Value::array(vec![Value::Object(Some(proc_entry))]));
    assert!(destroy(&mut fx.vm, player_pawn).unwrap());
    assert_eq!(fx.get(player_pawn, "bDeleteMe"), Value::Bool(true));
    assert!(fx.vm.log.iter().any(|l| l == EFFECTS_COORDINATOR_HEADLESS_LINE));
    assert!(fx.vm.log.iter().any(|l| l == GFX_MANAGER_HEADLESS_LINE));
}

#[test]
fn population_master_and_targetable_list_always_refuse_not_read_even_with_headless_enabled() {
    let mut fx = Fx::new(ParityMode::Off);
    enable_headless_destroy_presentation(&mut fx.vm).unwrap();
    let (_wg, _ec, pm, _gfx, tl) = fx.install_globals();
    let dummy = fx.item("Dummy_0");

    // 1. Non-empty OpportunityList refuses NotRead even with HeadlessDestroyPresentation ON.
    fx.set(pm, "OpportunityList", Value::array(vec![Value::Object(Some(dummy))]));
    let actor = fx.place_actor(fx.actor_c, "Actor_Pop");
    let w0 = fx.vm.space.heap.committed_writes();
    match destroy(&mut fx.vm, actor).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert_eq!(n.what, POPULATION_MASTER_NOT_READ);
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(fx.vm.space.heap.committed_writes(), w0);
    assert_eq!(fx.get(actor, "bPendingDelete"), Value::Bool(false));

    // 2. Empty OpportunityList + non-empty VehicleSpawnStationSlots[1].PooledVehicles -> NotRead write-free!
    fx.set(pm, "OpportunityList", Value::array(vec![]));
    let mut slot1 = fx
        .vm
        .space
        .classes
        .struct_layout(fx.vehicle_slot_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    slot1.fields[0] = Value::array(vec![Value::Object(Some(dummy))]);
    let slots_prop = prop_of(&fx.vm.space, pm, "VehicleSpawnStationSlots").unwrap();
    fx.vm
        .space
        .write(pm, PropAddr::element(slots_prop, 1), Value::Struct(Rc::new(slot1)))
        .unwrap();
    let w1 = fx.vm.space.heap.committed_writes();
    match destroy(&mut fx.vm, actor).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert_eq!(n.what, POPULATION_MASTER_NOT_READ);
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(fx.vm.space.heap.committed_writes(), w1);

    // Clear VehicleSpawnStationSlots[1] -> PopulationMaster becomes an exact no-op.
    let empty_slot = fx.vm.space.classes.struct_layout(fx.vehicle_slot_s).unwrap().zero().clone();
    fx.vm.space.write(pm, PropAddr::element(slots_prop, 1), empty_slot).unwrap();

    // 3. Non-empty TheTargetableList.FullTargetableList:
    //    - Non-ITargetable actors (WillowMind, WillowWeapon, WillowPickup, InteractionProxy, ResourcePoolManager) -> exact no-op!
    //    - ITargetable actors (WillowAIPawn, WillowProjectile) -> ALWAYS NotRead even with HeadlessDestroyPresentation ON!
    fx.set(tl, "FullTargetableList", Value::array(vec![Value::Object(Some(dummy))]));
    for (cls, label) in [
        (fx.willow_mind_c, "Mind_TL"),
        (fx.weapon_c, "Weapon_TL"),
        (fx.pickup_c, "Pickup_TL"),
        (fx.interaction_proxy_c, "Proxy_TL"),
        (fx.pool_mgr_c, "Pool_TL"),
    ] {
        let non_t = fx.place_actor(cls, label);
        assert!(destroy(&mut fx.vm, non_t).unwrap(), "{label} is not ITargetable -> exact no-op");
    }

    for (cls, label) in [(fx.willow_ai_pawn_c, "AIPawn_TL"), (fx.projectile_c, "Proj_TL")] {
        let targ = fx.place_actor(cls, label);
        let wt = fx.vm.space.heap.committed_writes();
        match destroy(&mut fx.vm, targ).unwrap_err() {
            VmError::NotYet(n) => {
                assert_eq!(n.missing, Missing::NotRead);
                assert_eq!(n.what, TARGETABLE_LIST_NOT_READ);
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
        assert_eq!(fx.vm.space.heap.committed_writes(), wt);
        assert_eq!(fx.get(targ, "bPendingDelete"), Value::Bool(false));
    }
}

#[test]
fn gearbox_mind_rule_engine_teardown_handles_idle_and_refuses_active_write_free() {
    let mut fx = Fx::new(ParityMode::Off);
    let factory = fx.item("AIFactory_0");
    let rule = fx.item("Rule_0");
    let ruleset = fx.item("RuleSet_0");

    // 1. Active RunningRules entry -> NotRead write-free (bPendingDelete & MyRuleEngine untouched).
    let mind1 = fx.place_actor(fx.willow_mind_c, "Mind_ActiveRule");
    let re1 = fx.vm.instantiate(fx.rule_engine_c, "RE_ActiveRule").unwrap();
    fx.set(re1, "RunningRules", Value::array(vec![Value::Object(Some(rule))]));
    fx.set(mind1, "MyRuleEngine", Value::Object(Some(re1)));
    let w0 = fx.vm.space.heap.committed_writes();
    match destroy(&mut fx.vm, mind1).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert_eq!(n.what, RULE_ENGINE_ACTIVE_NOT_READ);
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(fx.vm.space.heap.committed_writes(), w0);
    assert_eq!(fx.get(mind1, "bPendingDelete"), Value::Bool(false));
    assert_eq!(fx.get(mind1, "MyRuleEngine"), Value::Object(Some(re1)));

    // 2. TheAIFactory != None with CurRuleSet != None -> NotRead write-free!
    fx.set(re1, "RunningRules", Value::array(vec![]));
    fx.set(re1, "TheAIFactory", Value::Object(Some(factory)));
    fx.set(re1, "CurRuleSet", Value::Object(Some(ruleset)));
    let w1 = fx.vm.space.heap.committed_writes();
    assert!(matches!(
        destroy(&mut fx.vm, mind1),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what == RULE_ENGINE_ACTIVE_NOT_READ
    ));
    assert_eq!(fx.vm.space.heap.committed_writes(), w1);

    // 3. TheAIFactory != None with CurRuleSet == None and non-empty RuleSetStack -> NotRead write-free!
    fx.set(re1, "CurRuleSet", Value::Object(None));
    fx.set(re1, "RuleSetStack", Value::array(vec![Value::Object(Some(ruleset))]));
    assert!(matches!(
        destroy(&mut fx.vm, mind1),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what == RULE_ENGINE_ACTIVE_NOT_READ
    ));

    // 4. TheAIFactory != None with CurRuleSet == None and empty RuleSetStack -> idle! Clears MyRuleEngine = None.
    fx.set(re1, "RuleSetStack", Value::array(vec![]));
    assert!(destroy(&mut fx.vm, mind1).unwrap());
    assert_eq!(fx.get(mind1, "MyRuleEngine"), Value::Object(None));
    assert_eq!(fx.get(mind1, "bDeleteMe"), Value::Bool(true));

    // 5. TheAIFactory == None with RunningRules holding only None and non-empty RuleSetStack -> idle!
    //    Empties RunningRules and RuleSetStack unconditionally and writes MyRuleEngine = None (§2.2).
    let mind2 = fx.place_actor(fx.gearbox_mind_c, "Mind_NoFactory");
    let re2 = fx.vm.instantiate(fx.rule_engine_c, "RE_NoFactory").unwrap();
    fx.set(re2, "RunningRules", Value::array(vec![Value::Object(None)]));
    fx.set(re2, "CurRuleSet", Value::Object(Some(ruleset)));
    fx.set(re2, "RuleSetStack", Value::array(vec![Value::Object(Some(ruleset))]));
    fx.set(mind2, "MyRuleEngine", Value::Object(Some(re2)));
    assert!(destroy(&mut fx.vm, mind2).unwrap());
    assert!(fx.get(re2, "RunningRules").elements().unwrap().is_empty());
    assert!(fx.get(re2, "RuleSetStack").elements().unwrap().is_empty());
    assert_eq!(fx.get(mind2, "MyRuleEngine"), Value::Object(None));
    assert_eq!(fx.get(mind2, "bDeleteMe"), Value::Bool(true));
}

#[test]
fn player_controller_clears_pre_notification_fields_and_audit_rejects_unloaded_and_corrupt_decls() {
    let mut fx = Fx::new(ParityMode::Off);
    // 1. PlayerController (no Player, not local) clears CheatManager, PlayerInput, NavigationHandle before unlink.
    let pc = fx.place_actor(fx.player_controller_c, "PC_Idle");
    let (cm, pi, nav) = (fx.item("CM"), fx.item("PI"), fx.item("Nav"));
    fx.set(pc, "CheatManager", Value::Object(Some(cm)));
    fx.set(pc, "PlayerInput", Value::Object(Some(pi)));
    fx.set(pc, "NavigationHandle", Value::Object(Some(nav)));
    assert!(destroy(&mut fx.vm, pc).unwrap());
    assert_eq!(fx.get(pc, "CheatManager"), Value::Object(None));
    assert_eq!(fx.get(pc, "PlayerInput"), Value::Object(None));
    assert_eq!(fx.get(pc, "NavigationHandle"), Value::Object(None));
    assert_eq!(fx.get(pc, "bDeleteMe"), Value::Bool(true));

    // 2. Unloaded / short-slot stand-in WillowGlobals refuses NotRead with 0 writes and 0 loads.
    let cold_wg = fx
        .vm
        .space
        .alloc_stand_in(fx.willow_globals_c, "ColdWG", Origin::Default { class: fx.willow_globals_c })
        .unwrap();
    fx.vm.service::<WorldQuery>().unwrap().borrow_mut().set_globals(cold_wg);
    let actor = fx.place_actor(fx.actor_c, "Actor_ColdWG");
    let w0 = fx.vm.space.heap.committed_writes();
    assert!(matches!(
        destroy(&mut fx.vm, actor),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && !n.what.starts_with(PARTIAL_WRITES_PREFIX)
    ));
    assert_eq!(fx.vm.space.heap.committed_writes(), w0);

    // 2b. Unloaded manager (TheEffectsCoordinator) and unloaded MyRuleEngine refuse NotRead with 0 writes and 0 loads.
    let wg_ok = fx.vm.instantiate(fx.willow_globals_c, "WG_ColdMgr").unwrap();
    let cold_ec = fx
        .vm
        .space
        .alloc_stand_in(fx.effects_coord_c, "ColdEC", Origin::Default { class: fx.effects_coord_c })
        .unwrap();
    fx.set(wg_ok, "TheEffectsCoordinator", Value::Object(Some(cold_ec)));
    fx.vm.service::<WorldQuery>().unwrap().borrow_mut().set_globals(wg_ok);
    let w_ec = fx.vm.space.heap.committed_writes();
    assert!(matches!(
        destroy(&mut fx.vm, actor),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && !n.what.starts_with(PARTIAL_WRITES_PREFIX)
    ));
    assert_eq!(fx.vm.space.heap.committed_writes(), w_ec);

    fx.set(wg_ok, "TheEffectsCoordinator", Value::Object(None));
    let mind_cold_re = fx.place_actor(fx.gearbox_mind_c, "Mind_ColdRE");
    let cold_re = fx
        .vm
        .space
        .alloc_stand_in(fx.rule_engine_c, "ColdRE", Origin::Default { class: fx.rule_engine_c })
        .unwrap();
    fx.set(mind_cold_re, "MyRuleEngine", Value::Object(Some(cold_re)));
    let w_re = fx.vm.space.heap.committed_writes();
    assert!(matches!(
        destroy(&mut fx.vm, mind_cold_re),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && !n.what.starts_with(PARTIAL_WRITES_PREFIX)
    ));
    assert_eq!(fx.vm.space.heap.committed_writes(), w_re);
    assert_eq!(fx.get(mind_cold_re, "bPendingDelete"), Value::Bool(false));

    // 3. Corrupt array_dim != 1 on ThePopulationMaster -> VmError::Script with 0 writes.
    let obj_p = PropKind::Object { class: fx.object_c };
    let bad_wg_c = reg_class(
        &mut fx.vm.space,
        "Test.BadWillowGlobals",
        Some(fx.object_c),
        vec![("ThePopulationMaster", obj_p, 2)],
    );
    let bad_wg = fx.vm.instantiate(bad_wg_c, "BadWG").unwrap();
    fx.vm.service::<WorldQuery>().unwrap().borrow_mut().set_globals(bad_wg);
    let w1 = fx.vm.space.heap.committed_writes();
    assert!(matches!(destroy(&mut fx.vm, actor), Err(VmError::Script { .. })));
    assert_eq!(fx.vm.space.heap.committed_writes(), w1);
}

#[test]
fn reference_mode_is_completely_unchanged() {
    let mut fx = Fx::new(ParityMode::Reference);
    assert!(matches!(
        enable_headless_destroy_presentation(&mut fx.vm),
        Err(VmError::Registration { key, .. }) if key == HEADLESS_DESTROY_PRESENTATION_KEY
    ));
    let (_wg, _ec, pm, _gfx, _tl) = fx.install_globals();
    let dummy = fx.item("Dummy_Ref");
    fx.set(pm, "OpportunityList", Value::array(vec![Value::Object(Some(dummy))]));

    // Controller destroy in Reference stays the C++ stand-in (ignores Off notification & RuleEngine).
    let mind = fx.place_actor(fx.willow_mind_c, "Mind_Ref");
    let re = fx.vm.instantiate(fx.rule_engine_c, "RE_Ref").unwrap();
    fx.set(re, "RunningRules", Value::array(vec![Value::Object(Some(dummy))]));
    fx.set(mind, "MyRuleEngine", Value::Object(Some(re)));
    assert!(destroy(&mut fx.vm, mind).unwrap());
    assert_eq!(fx.get(mind, "bDeleteMe"), Value::Bool(true));
    assert_eq!(fx.get(mind, "bPendingDelete"), Value::Bool(false));
    assert_eq!(fx.get(mind, "MyRuleEngine"), Value::Object(Some(re)), "Reference stand-in leaves MyRuleEngine");
}

#[test]
fn package_backed_interface_check_is_load_free_when_interface_not_loaded() {
    use ow_package::testkit::reflect::toy_array_of;
    use ow_package::testkit::script::ScriptToy;

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "ObjectProperty",
        "BoolProperty",
        "ByteProperty",
        "ArrayProperty",
    ]);
    let object = t.class("Object", 0);
    let actor = t.class("Actor", object);
    for b in ["bStatic", "bNoDelete", "bPendingDelete", "bDeleteMe", "bNetTemporary"] {
        t.prop("Bool", actor, b, 0, 0);
    }
    t.prop("Byte", actor, "Role", 0, 0);
    t.prop("Object", actor, "Owner", 0, object);
    t.prop("Object", actor, "Base", 0, object);
    for arr in ["Attached", "Touching", "GeneratedEvents"] {
        toy_array_of(&mut t, actor, arr, "Object", object);
    }
    let tl_cls = t.class("TargetableList", object);
    toy_array_of(&mut t, tl_cls, "FullTargetableList", "Object", object);
    toy_array_of(&mut t, tl_cls, "TargetableAllegianceMap", "Object", object);
    let wg_cls = t.class("GearboxEngineGlobals", object);
    t.prop("Object", wg_cls, "TheTargetableList", 0, tl_cls);

    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow_destroy_load_free_iface_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Engine.upk"), &bytes).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let actor_c = vm.find_class("Engine.Actor").unwrap();
    let tl_c = vm.find_class("Engine.TargetableList").unwrap();
    let wg_c = vm.find_class("Engine.GearboxEngineGlobals").unwrap();
    let obj_c = vm.find_class("Engine.Object").unwrap();
    let actors = vm.add_service(Actors::new(actor_c)).unwrap();
    let wi = vm.instantiate(actor_c, "WI").unwrap();
    actors.borrow_mut().place_world_info(wi).unwrap();
    crate::query::install(&mut vm).unwrap();

    let wg = vm.instantiate(wg_c, "WG").unwrap();
    let tl = vm.instantiate(tl_c, "TL").unwrap();
    let entry = vm.instantiate(obj_c, "Entry").unwrap();
    set_field(&mut vm.space, tl, "FullTargetableList", Value::array(vec![Value::Object(Some(entry))])).unwrap();
    set_field(&mut vm.space, wg, "TheTargetableList", Value::Object(Some(tl))).unwrap();
    vm.service::<WorldQuery>().unwrap().borrow_mut().set_globals(wg);

    let a = vm.instantiate(actor_c, "A").unwrap();
    set_field(&mut vm.space, a, "Role", Value::Byte(ROLE_AUTHORITY)).unwrap();
    actors.borrow_mut().place(a).unwrap();

    // Engine.ITargetable is NOT loaded in this package-backed world -> must refuse NotRead with ZERO loads and 0 writes!
    let loads0 = (vm.defs.load_transitions(), vm.class_code_loads());
    let writes0 = vm.space.heap.committed_writes();
    match destroy(&mut vm, a).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("Engine.ITargetable"), "{n}");
        }
        other => panic!("expected NotRead for unloaded interface, got {other:?}"),
    }
    assert_eq!((vm.defs.load_transitions(), vm.class_code_loads()), loads0, "0 loads allowed");
    assert_eq!(vm.space.heap.committed_writes(), writes0, "0 writes allowed");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn targetable_allegiance_map_only_refuses_not_read_under_both_settings() {
    for enable_headless in [false, true] {
        let mut fx = Fx::new(ParityMode::Off);
        if enable_headless {
            enable_headless_destroy_presentation(&mut fx.vm).unwrap();
        }
        let (_wg, _ec, pm, _gfx, tl) = fx.install_globals();
        let dummy = fx.item("Dummy_MapOnly");

        // Also confirm ThePopulationMaster refuses NotRead under BOTH headless settings.
        fx.set(pm, "OpportunityList", Value::array(vec![Value::Object(Some(dummy))]));
        let pop_actor = fx.place_actor(fx.actor_c, "Actor_PopBoth");
        let wp = fx.vm.space.heap.committed_writes();
        assert!(matches!(
            destroy(&mut fx.vm, pop_actor),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what == POPULATION_MASTER_NOT_READ
        ));
        assert_eq!(fx.vm.space.heap.committed_writes(), wp);
        fx.set(pm, "OpportunityList", Value::array(vec![]));

        // FullTargetableList is EMPTY, but TargetableAllegianceMap has a non-empty entry!
        let mut map_val = fx
            .vm
            .space
            .classes
            .struct_layout(fx.multimap_s)
            .unwrap()
            .zero()
            .as_struct()
            .unwrap()
            .clone();
        map_val.fields[0] = Value::array(vec![Value::Object(Some(dummy))]);
        map_val.fields[1] = Value::Int(1);
        fx.set(tl, "TargetableAllegianceMap", Value::Struct(Rc::new(map_val)));

        // Non-ITargetable (WillowMind) -> exact no-op, destroys cleanly.
        let mind = fx.place_actor(fx.willow_mind_c, "Mind_MapOnly");
        assert!(destroy(&mut fx.vm, mind).unwrap());
        assert_eq!(fx.get(mind, "bDeleteMe"), Value::Bool(true));

        // ITargetable (WillowAIPawn, WillowProjectile) -> ALWAYS NotRead with 0 writes!
        for (cls, label) in [(fx.willow_ai_pawn_c, "AIPawn_MapOnly"), (fx.projectile_c, "Proj_MapOnly")] {
            let a = fx.place_actor(cls, label);
            let w0 = fx.vm.space.heap.committed_writes();
            match destroy(&mut fx.vm, a).unwrap_err() {
                VmError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::NotRead);
                    assert_eq!(n.what, TARGETABLE_ALLEGIANCE_MAP_NOT_READ);
                    assert!(n.what.contains("TargetableAllegianceMap"), "{n}");
                    assert!(!n.what.starts_with(PARTIAL_WRITES_PREFIX));
                }
                other => panic!("{label} (headless={enable_headless}): expected NotRead, got {other:?}"),
            }
            assert_eq!(fx.vm.space.heap.committed_writes(), w0);
            assert_eq!(fx.get(a, "bPendingDelete"), Value::Bool(false));
        }
    }
}

#[test]
fn post_destroyed_callback_rechecks_live_managers_and_rule_engine_and_logs_only_at_commit() {
    use ow_core::ObjectPath;
    use ow_vm::api::FunctionDecl;

    // 1. Preflight alone with HeadlessDestroyPresentation ON and non-empty Processes must emit ZERO log lines!
    {
        let mut fx = Fx::new(ParityMode::Off);
        enable_headless_destroy_presentation(&mut fx.vm).unwrap();
        let (_wg, ec, _pm, _gfx, _tl) = fx.install_globals();
        let proc0 = fx.item("Proc_PreflightOnly");
        fx.set(ec, "Processes", Value::array(vec![Value::Object(Some(proc0))]));
        let actor = fx.place_actor(fx.actor_c, "Actor_PreflightOnly");
        let log_before = fx.vm.log.len();
        let actors = actors_of(&fx.vm).unwrap();
        assert!(matches!(destroy_preflight(&fx.vm, &actors, actor).unwrap(), Preflight::Run(Some(_))));
        assert_eq!(fx.vm.log.len(), log_before, "destroy_preflight must never emit R1 log lines");
    }

    // 2. Destroyed() callback activating an initially-empty PopulationMaster -> PARTIAL_WRITES + NotRead!
    {
        let mut fx = Fx::new(ParityMode::Off);
        let (_wg, _ec, pm, _gfx, _tl) = fx.install_globals();
        let dummy = fx.item("CallbackTracker");
        let cb_actor_c = reg_class(&mut fx.vm.space, "Test.PopCallbackActor", Some(fx.actor_c), vec![]);
        let decl = FunctionDecl::native(
            ObjectPath::parse("Test.PopCallbackActor.Destroyed").unwrap(),
            "PopCallbackActor.Destroyed()",
        )
        .with_owner(cb_actor_c);
        let f_dest = fx.vm.declare_function(decl).unwrap();
        fx.vm.declare_method(cb_actor_c, "Destroyed", None, f_dest).unwrap();
        fx.vm
            .register_native_for(
                f_dest,
                Rc::new(move |c| {
                    set_field(&mut c.vm.space, pm, "OpportunityList", Value::array(vec![Value::Object(Some(dummy))]))?;
                    Ok(Value::None)
                }),
            )
            .unwrap();

        let a = fx.place_actor(cb_actor_c, "CB_Pop");
        match destroy(&mut fx.vm, a).unwrap_err() {
            VmError::NotYet(n) => {
                assert_eq!(n.missing, Missing::NotRead);
                assert!(n.what.starts_with(PARTIAL_WRITES_PREFIX), "{n}");
                assert!(n.what.ends_with(POPULATION_MASTER_NOT_READ), "{n}");
            }
            other => panic!("expected PARTIAL_WRITES + NotRead, got {other:?}"),
        }
        assert_eq!(fx.get(a, "bPendingDelete"), Value::Bool(true));
        assert_eq!(fx.get(a, "bDeleteMe"), Value::Bool(false));
    }

    // 3. Destroyed() callback activating an initially-idle RuleEngine on the SAME RuleEngine object -> PARTIAL_WRITES + NotRead!
    {
        let mut fx = Fx::new(ParityMode::Off);
        let rule = fx.item("MidDestroyRule");
        let cb_mind_c = reg_class(&mut fx.vm.space, "Test.RuleCallbackMind", Some(fx.willow_mind_c), vec![]);
        let mind = fx.place_actor(cb_mind_c, "CB_Mind");
        let re = fx.vm.instantiate(fx.rule_engine_c, "CB_RE").unwrap();
        fx.set(mind, "MyRuleEngine", Value::Object(Some(re)));
        let decl = FunctionDecl::native(
            ObjectPath::parse("Test.RuleCallbackMind.Destroyed").unwrap(),
            "RuleCallbackMind.Destroyed()",
        )
        .with_owner(cb_mind_c);
        let f_dest = fx.vm.declare_function(decl).unwrap();
        fx.vm.declare_method(cb_mind_c, "Destroyed", None, f_dest).unwrap();
        fx.vm
            .register_native_for(
                f_dest,
                Rc::new(move |c| {
                    set_field(&mut c.vm.space, re, "RunningRules", Value::array(vec![Value::Object(Some(rule))]))?;
                    Ok(Value::None)
                }),
            )
            .unwrap();

        match destroy(&mut fx.vm, mind).unwrap_err() {
            VmError::NotYet(n) => {
                assert_eq!(n.missing, Missing::NotRead);
                assert!(n.what.starts_with(PARTIAL_WRITES_PREFIX), "{n}");
                assert!(n.what.ends_with(RULE_ENGINE_ACTIVE_NOT_READ), "{n}");
            }
            other => panic!("expected PARTIAL_WRITES + NotRead, got {other:?}"),
        }
        assert_eq!(fx.get(mind, "MyRuleEngine"), Value::Object(Some(re)));
    }

    // 4. Destroyed() callback populating TheEffectsCoordinator.Processes mid-destroy:
    //    - with HeadlessDestroyPresentation OFF -> PARTIAL_WRITES + NotPorted!
    //    - with HeadlessDestroyPresentation ON  -> succeeds and logs EFFECTS_COORDINATOR_HEADLESS_LINE at commit!
    for enable_headless in [false, true] {
        let mut fx = Fx::new(ParityMode::Off);
        if enable_headless {
            enable_headless_destroy_presentation(&mut fx.vm).unwrap();
        }
        let (_wg, ec, _pm, _gfx, _tl) = fx.install_globals();
        let proc0 = fx.item("MidDestroyProc");
        let cb_c = reg_class(&mut fx.vm.space, "Test.EffectsCallbackActor", Some(fx.actor_c), vec![]);
        let decl = FunctionDecl::native(
            ObjectPath::parse("Test.EffectsCallbackActor.Destroyed").unwrap(),
            "EffectsCallbackActor.Destroyed()",
        )
        .with_owner(cb_c);
        let f_dest = fx.vm.declare_function(decl).unwrap();
        fx.vm.declare_method(cb_c, "Destroyed", None, f_dest).unwrap();
        fx.vm
            .register_native_for(
                f_dest,
                Rc::new(move |c| {
                    set_field(&mut c.vm.space, ec, "Processes", Value::array(vec![Value::Object(Some(proc0))]))?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
        let a = fx.place_actor(cb_c, "CB_EC");
        if enable_headless {
            assert!(destroy(&mut fx.vm, a).unwrap());
            assert_eq!(fx.get(a, "bDeleteMe"), Value::Bool(true));
            assert!(fx.vm.log.iter().any(|l| l == EFFECTS_COORDINATOR_HEADLESS_LINE));
        } else {
            match destroy(&mut fx.vm, a).unwrap_err() {
                VmError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::NotPorted);
                    assert!(n.what.starts_with(PARTIAL_WRITES_PREFIX), "{n}");
                    assert!(n.what.ends_with(EFFECTS_COORDINATOR_NOT_PORTED), "{n}");
                }
                other => panic!("expected PARTIAL_WRITES + NotPorted, got {other:?}"),
            }
        }
    }
}

#[test]
fn targetable_allegiance_map_occupancy_distinguishes_bookkeeping_from_live_and_opaque() {
    // 1. Direct Elements=[] with non-zero HashSize=8 -> confirmed empty, destroys cleanly for ITargetable actors.
    {
        let mut fx = Fx::new(ParityMode::Off);
        let (_wg, _ec, _pm, _gfx, tl) = fx.install_globals();
        let mut map_val = fx
            .vm
            .space
            .classes
            .struct_layout(fx.multimap_s)
            .unwrap()
            .zero()
            .as_struct()
            .unwrap()
            .clone();
        map_val.fields[0] = Value::array(vec![]);
        map_val.fields[1] = Value::Int(8);
        fx.set(tl, "TargetableAllegianceMap", Value::Struct(Rc::new(map_val)));

        let pawn = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_DirectBookkeeping");
        assert!(destroy(&mut fx.vm, pawn).unwrap());
        assert_eq!(fx.get(pawn, "bDeleteMe"), Value::Bool(true));

        let proj = fx.place_actor(fx.projectile_c, "Proj_DirectBookkeeping");
        assert!(destroy(&mut fx.vm, proj).unwrap());
        assert_eq!(fx.get(proj, "bDeleteMe"), Value::Bool(true));
    }

    // 2. Cooked Core.Object.MultiMap_Mirror shape (Pairs: Set_Mirror -> Elements: SparseArray_Mirror):
    //    - 2 freed slots (Elements=[1, 2], NumFreeIndices=2, FirstFreeIndex=0, HashSize=8) -> Empty (destroys cleanly).
    //    - 1 live slot   (Elements=[1, 2], NumFreeIndices=1, FirstFreeIndex=0, HashSize=8) -> Occupied (NotRead, 0 writes).
    {
        let mut fx = Fx::new(ParityMode::Off);
        let obj = PropKind::Object { class: fx.object_c };
        let objs = PropKind::Array(Box::new(obj));
        let ints = PropKind::Array(Box::new(PropKind::Int));
        let sparse_s = reg_struct(
            &mut fx.vm.space,
            "Test.SparseArray_Mirror",
            vec![
                ("Elements", ints),
                ("FirstFreeIndex", PropKind::Int),
                ("NumFreeIndices", PropKind::Int),
            ],
        );
        let set_s = reg_struct(
            &mut fx.vm.space,
            "Test.Set_Mirror",
            vec![
                ("Elements", PropKind::Struct(sparse_s)),
                ("HashSize", PropKind::Int),
            ],
        );
        let cooked_mm_s = reg_struct(
            &mut fx.vm.space,
            "Test.CookedMultiMap_Mirror",
            vec![("Pairs", PropKind::Struct(set_s))],
        );
        let cooked_tl_c = reg_class(
            &mut fx.vm.space,
            "Test.CookedTargetableList",
            Some(fx.object_c),
            vec![
                ("FullTargetableList", objs, 1),
                ("TargetableAllegianceMap", PropKind::Struct(cooked_mm_s), 1),
            ],
        );
        let (wg, _ec, _pm, _gfx, _tl) = fx.install_globals();
        let tl = fx.vm.instantiate(cooked_tl_c, "CookedTL").unwrap();
        fx.set(wg, "TheTargetableList", Value::Object(Some(tl)));

        let make_cooked_map = |space: &ObjectSpace, elems: Vec<Value>, num_free: i32, hash_size: i32| -> Value {
            let mut sparse = space.classes.struct_layout(sparse_s).unwrap().zero().as_struct().unwrap().clone();
            sparse.fields[0] = Value::array(elems);
            sparse.fields[1] = Value::Int(0);
            sparse.fields[2] = Value::Int(num_free);
            let mut set = space.classes.struct_layout(set_s).unwrap().zero().as_struct().unwrap().clone();
            set.fields[0] = Value::Struct(Rc::new(sparse));
            set.fields[1] = Value::Int(hash_size);
            let mut mm = space.classes.struct_layout(cooked_mm_s).unwrap().zero().as_struct().unwrap().clone();
            mm.fields[0] = Value::Struct(Rc::new(set));
            Value::Struct(Rc::new(mm))
        };

        // 2 slots, 2 free -> 0 live elements -> destroys cleanly.
        let empty_val = make_cooked_map(&fx.vm.space, vec![Value::Int(1), Value::Int(2)], 2, 8);
        fx.set(tl, "TargetableAllegianceMap", empty_val);
        let pawn_ok = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_CookedEmpty");
        assert!(destroy(&mut fx.vm, pawn_ok).unwrap());
        assert_eq!(fx.get(pawn_ok, "bDeleteMe"), Value::Bool(true));

        // 2 slots, 1 free -> 1 live element -> NotRead naming TargetableAllegianceMap, 0 writes.
        let live_val = make_cooked_map(&fx.vm.space, vec![Value::Int(1), Value::Int(2)], 1, 8);
        fx.set(tl, "TargetableAllegianceMap", live_val);
        let pawn_refuse = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_CookedLive");
        let w0 = fx.vm.space.heap.committed_writes();
        match destroy(&mut fx.vm, pawn_refuse).unwrap_err() {
            VmError::NotYet(n) => {
                assert_eq!(n.missing, Missing::NotRead);
                assert_eq!(n.what, TARGETABLE_ALLEGIANCE_MAP_NOT_READ);
                assert!(n.what.contains("TargetableAllegianceMap"), "{n}");
            }
            other => panic!("expected NotRead for live cooked MultiMap_Mirror, got {other:?}"),
        }
        assert_eq!(fx.vm.space.heap.committed_writes(), w0);
        assert_eq!(fx.get(pawn_refuse, "bPendingDelete"), Value::Bool(false));
    }

    // 3. Opaque native mirror struct without recognized Pairs/Elements count fields:
    //    - All-zero -> Empty (destroys cleanly).
    //    - Any non-zero field -> OpaqueNonZero -> NotRead naming TargetableAllegianceMap with 0 writes.
    {
        let mut fx = Fx::new(ParityMode::Off);
        let obj = PropKind::Object { class: fx.object_c };
        let objs = PropKind::Array(Box::new(obj));
        let opaque_s = reg_struct(&mut fx.vm.space, "Test.OpaqueMirror", vec![("RawWord", PropKind::Int)]);
        let opaque_tl_c = reg_class(
            &mut fx.vm.space,
            "Test.OpaqueTargetableList",
            Some(fx.object_c),
            vec![
                ("FullTargetableList", objs, 1),
                ("TargetableAllegianceMap", PropKind::Struct(opaque_s), 1),
            ],
        );
        let (wg, _ec, _pm, _gfx, _tl) = fx.install_globals();
        let tl = fx.vm.instantiate(opaque_tl_c, "OpaqueTL").unwrap();
        fx.set(wg, "TheTargetableList", Value::Object(Some(tl)));

        // All-zero opaque mirror -> destroys cleanly.
        let pawn_zero = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_OpaqueZero");
        assert!(destroy(&mut fx.vm, pawn_zero).unwrap());
        assert_eq!(fx.get(pawn_zero, "bDeleteMe"), Value::Bool(true));

        // Non-zero opaque mirror -> refuses NotRead naming TargetableAllegianceMap, 0 writes.
        let mut opaque_nz = fx
            .vm
            .space
            .classes
            .struct_layout(opaque_s)
            .unwrap()
            .zero()
            .as_struct()
            .unwrap()
            .clone();
        opaque_nz.fields[0] = Value::Int(42);
        fx.set(tl, "TargetableAllegianceMap", Value::Struct(Rc::new(opaque_nz)));

        let pawn_nz = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_OpaqueNonZero");
        let w0 = fx.vm.space.heap.committed_writes();
        match destroy(&mut fx.vm, pawn_nz).unwrap_err() {
            VmError::NotYet(n) => {
                assert_eq!(n.missing, Missing::NotRead);
                assert_eq!(n.what, TARGETABLE_ALLEGIANCE_MAP_NOT_READ);
                assert!(n.what.contains("TargetableAllegianceMap"), "{n}");
            }
            other => panic!("expected NotRead for opaque non-zero mirror, got {other:?}"),
        }
        assert_eq!(fx.vm.space.heap.committed_writes(), w0);
        assert_eq!(fx.get(pawn_nz, "bPendingDelete"), Value::Bool(false));
    }
}

#[test]
fn interface_mismatch_skips_unused_manager_fields_while_preserving_residency_and_empty_noop() {
    // 1. Non-IGFxActorMovie / non-ITargetable actors destroy cleanly even when TheGFxManager and TheTargetableList
    //    lack or malform MoviePools / FullTargetableList / TargetableAllegianceMap, while implementing actors still
    //    fail write-free and cold managers still refuse NotRead.
    {
        let mut fx = Fx::new(ParityMode::Off);
        let (wg, _ec, _pm, _gfx, _tl) = fx.install_globals();

        let bad_gfx_c = reg_class(
            &mut fx.vm.space,
            "Test.MalformedGFxManager",
            Some(fx.object_c),
            vec![("MoviePools", PropKind::Int, 1)],
        );
        let bad_tl_c = reg_class(
            &mut fx.vm.space,
            "Test.MissingFieldsTargetableList",
            Some(fx.object_c),
            vec![],
        );
        let bad_gfx = fx.vm.instantiate(bad_gfx_c, "BadGFx").unwrap();
        let bad_tl = fx.vm.instantiate(bad_tl_c, "BadTL").unwrap();
        fx.set(wg, "TheGFxManager", Value::Object(Some(bad_gfx)));
        fx.set(wg, "TheTargetableList", Value::Object(Some(bad_tl)));

        // Non-implementing actors (WillowMind, WillowWeapon) skip MoviePools / TargetableList field checks!
        let mind = fx.place_actor(fx.willow_mind_c, "Mind_SkipMalformed");
        assert!(destroy(&mut fx.vm, mind).unwrap());
        assert_eq!(fx.get(mind, "bDeleteMe"), Value::Bool(true));

        let weapon = fx.place_actor(fx.weapon_c, "Weapon_SkipMalformed");
        assert!(destroy(&mut fx.vm, weapon).unwrap());
        assert_eq!(fx.get(weapon, "bDeleteMe"), Value::Bool(true));

        // Implementing actors still validate the manager fields and fail write-free with VmError::Script!
        let player_pawn = fx.place_actor(fx.willow_player_pawn_c, "PlayerPawn_BadGFx");
        let w0 = fx.vm.space.heap.committed_writes();
        assert!(matches!(destroy(&mut fx.vm, player_pawn), Err(VmError::Script { .. })));
        assert_eq!(fx.vm.space.heap.committed_writes(), w0);

        fx.set(wg, "TheGFxManager", Value::Object(None));
        let ai_pawn = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_BadTL");
        let w1 = fx.vm.space.heap.committed_writes();
        assert!(matches!(destroy(&mut fx.vm, ai_pawn), Err(VmError::Script { .. })));
        assert_eq!(fx.vm.space.heap.committed_writes(), w1);

        // Cold/unloaded manager stand-in STILL refuses NotRead even for non-implementing actors!
        let cold_tl = fx
            .vm
            .space
            .alloc_stand_in(
                fx.targetable_list_c,
                "ColdTL",
                Origin::Default { class: fx.targetable_list_c },
            )
            .unwrap();
        fx.set(wg, "TheTargetableList", Value::Object(Some(cold_tl)));
        let mind_cold = fx.place_actor(fx.willow_mind_c, "Mind_ColdTL");
        let w2 = fx.vm.space.heap.committed_writes();
        assert!(matches!(
            destroy(&mut fx.vm, mind_cold),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("TheTargetableList")
        ));
        assert_eq!(fx.vm.space.heap.committed_writes(), w2);

        fx.set(wg, "TheTargetableList", Value::Object(None));
        let cold_gfx = fx
            .vm
            .space
            .alloc_stand_in(fx.gfx_mgr_c, "ColdGFx", Origin::Default { class: fx.gfx_mgr_c })
            .unwrap();
        fx.set(wg, "TheGFxManager", Value::Object(Some(cold_gfx)));
        let mind_cold_gfx = fx.place_actor(fx.willow_mind_c, "Mind_ColdGFx");
        let w3 = fx.vm.space.heap.committed_writes();
        assert!(matches!(
            destroy(&mut fx.vm, mind_cold_gfx),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("TheGFxManager")
        ));
        assert_eq!(fx.vm.space.heap.committed_writes(), w3);
    }

    // 2. Package-backed world with unloaded Engine.ITargetable + EMPTY TargetableList preserves empty-manager no-op
    //    with 0 class/code loads!
    {
        use ow_package::testkit::reflect::toy_array_of;
        use ow_package::testkit::script::ScriptToy;

        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ObjectProperty",
            "BoolProperty",
            "ByteProperty",
            "ArrayProperty",
        ]);
        let object = t.class("Object", 0);
        let actor = t.class("Actor", object);
        for b in ["bStatic", "bNoDelete", "bPendingDelete", "bDeleteMe", "bNetTemporary"] {
            t.prop("Bool", actor, b, 0, 0);
        }
        t.prop("Byte", actor, "Role", 0, 0);
        t.prop("Object", actor, "Owner", 0, object);
        t.prop("Object", actor, "Base", 0, object);
        for arr in ["Attached", "Touching", "GeneratedEvents"] {
            toy_array_of(&mut t, actor, arr, "Object", object);
        }
        let tl_cls = t.class("TargetableList", object);
        toy_array_of(&mut t, tl_cls, "FullTargetableList", "Object", object);
        toy_array_of(&mut t, tl_cls, "TargetableAllegianceMap", "Object", object);
        let wg_cls = t.class("GearboxEngineGlobals", object);
        t.prop("Object", wg_cls, "TheTargetableList", 0, tl_cls);

        let bytes = t.build();
        let dir = std::env::temp_dir().join(format!("ow_destroy_load_free_iface_empty_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Engine.upk"), &bytes).unwrap();

        let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let actor_c = vm.find_class("Engine.Actor").unwrap();
        let tl_c = vm.find_class("Engine.TargetableList").unwrap();
        let wg_c = vm.find_class("Engine.GearboxEngineGlobals").unwrap();
        let actors = vm.add_service(Actors::new(actor_c)).unwrap();
        let wi = vm.instantiate(actor_c, "WI").unwrap();
        actors.borrow_mut().place_world_info(wi).unwrap();
        crate::query::install(&mut vm).unwrap();

        let wg = vm.instantiate(wg_c, "WG").unwrap();
        let tl = vm.instantiate(tl_c, "TL_Empty").unwrap();
        set_field(&mut vm.space, wg, "TheTargetableList", Value::Object(Some(tl))).unwrap();
        vm.service::<WorldQuery>().unwrap().borrow_mut().set_globals(wg);

        let a = vm.instantiate(actor_c, "A_EmptyNoop").unwrap();
        set_field(&mut vm.space, a, "Role", Value::Byte(ROLE_AUTHORITY)).unwrap();
        actors.borrow_mut().place(a).unwrap();

        let loads0 = (vm.defs.load_transitions(), vm.class_code_loads());
        assert!(destroy(&mut vm, a).unwrap());
        assert_eq!((vm.defs.load_transitions(), vm.class_code_loads()), loads0, "0 loads allowed");
        let p = prop_of(&vm.space, a, "bDeleteMe").unwrap();
        assert_eq!(vm.space.read(a, PropAddr::scalar(p)).unwrap(), &Value::Bool(true));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn off_receiver_residency_and_required_player_controller_clears() {
    // 1. Cold/slotless Actor and PlayerController receivers refuse in Off with typed NotRead (never SlotMissing)
    //    and 0 committed writes.
    {
        let mut fx = Fx::new(ParityMode::Off);
        for (cls, label) in [(fx.actor_c, "ColdActor"), (fx.player_controller_c, "ColdPC")] {
            let cold = fx
                .vm
                .space
                .alloc_stand_in(cls, label, Origin::Default { class: cls })
                .unwrap();
            let w0 = fx.vm.space.heap.committed_writes();
            match destroy(&mut fx.vm, cold).unwrap_err() {
                VmError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::NotRead);
                    assert!(n.what.contains("Actor.Destroy"), "{n}");
                }
                other => panic!("{label}: expected typed NotRead (not SlotMissing), got {other:?}"),
            }
            assert_eq!(fx.vm.space.heap.committed_writes(), w0);
        }
    }

    // 2. PlayerController subclasses missing CheatManager, PlayerInput, or NavigationHandle refuse write-free
    //    as VmError::Script with 0 committed writes and bPendingDelete unchanged.
    for missing_field in ["CheatManager", "PlayerInput", "NavigationHandle"] {
        let mut space = ObjectSpace::new();
        let object_c = reg_class(&mut space, "Core.Object", None, vec![]);
        let obj = PropKind::Object { class: object_c };
        let objs = PropKind::Array(Box::new(obj.clone()));
        let actor_c = reg_class(
            &mut space,
            "Engine.Actor",
            Some(object_c),
            vec![
                ("bStatic", PropKind::Bool, 1),
                ("bNoDelete", PropKind::Bool, 1),
                ("bPendingDelete", PropKind::Bool, 1),
                ("bDeleteMe", PropKind::Bool, 1),
                ("bNetTemporary", PropKind::Bool, 1),
                ("Role", PropKind::Byte { enum_: None }, 1),
                ("Owner", obj.clone(), 1),
                ("Base", obj.clone(), 1),
                ("Attached", objs.clone(), 1),
                ("Touching", objs.clone(), 1),
                ("GeneratedEvents", objs.clone(), 1),
                ("Components", objs.clone(), 1),
            ],
        );
        let wi_c = reg_class(
            &mut space,
            "Engine.WorldInfo",
            Some(actor_c),
            vec![
                ("ControllerList", obj.clone(), 1),
                ("PawnList", obj.clone(), 1),
            ],
        );
        let mut ctrl_props = vec![
            ("NextController", obj.clone(), 1),
            ("Pawn", obj.clone(), 1),
            ("bIsPlayer", PropKind::Bool, 1),
            ("ResourcePoolManager", obj.clone(), 1),
        ];
        if missing_field != "NavigationHandle" {
            ctrl_props.push(("NavigationHandle", obj.clone(), 1));
        }
        let ctrl_c = reg_class(&mut space, "Engine.Controller", Some(actor_c), ctrl_props);
        let mut pc_props = vec![
            ("Player", obj.clone(), 1),
            ("bPendingDestroy", PropKind::Bool, 1),
        ];
        if missing_field != "CheatManager" {
            pc_props.push(("CheatManager", obj.clone(), 1));
        }
        if missing_field != "PlayerInput" {
            pc_props.push(("PlayerInput", obj.clone(), 1));
        }
        let pc_c = reg_class(&mut space, "Engine.PlayerController", Some(ctrl_c), pc_props);

        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let actors = vm.add_service(Actors::new(actor_c)).unwrap();
        let wi = vm.instantiate(wi_c, "WorldInfo_0").unwrap();
        actors.borrow_mut().place_world_info(wi).unwrap();
        crate::query::install(&mut vm).unwrap();

        let pc = vm.instantiate(pc_c, "PC_MissingField").unwrap();
        set_field(&mut vm.space, pc, "Role", Value::Byte(ROLE_AUTHORITY)).unwrap();
        actors.borrow_mut().place(pc).unwrap();

        let w0 = vm.space.heap.committed_writes();
        match destroy(&mut vm, pc).unwrap_err() {
            VmError::Script { message, .. } => {
                assert!(message.contains(missing_field), "missing {missing_field}: {message}");
            }
            other => panic!("missing {missing_field}: expected VmError::Script, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), w0);
        let p = prop_of(&vm.space, pc, "bPendingDelete").unwrap();
        assert_eq!(vm.space.read(pc, PropAddr::scalar(p)).unwrap(), &Value::Bool(false));
    }
}

/// Sol r2 finding 1 (MED): retrying `Destroy` on an already-freed handle returns `Ok(true)` in `ParityMode::Off`
/// (and `ParityMode::Reference`) instead of `HeapError::Stale`, while live unloaded handles still refuse `NotRead`.
#[test]
fn destroy_retrying_freed_handle_returns_ok_true_in_off() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut fx = Fx::new(mode);
        let doomed = fx.place_actor(fx.actor_c, "FreedActor");
        fx.vm.space.heap.free(doomed).unwrap();
        let w0 = fx.vm.space.heap.committed_writes();
        assert!(destroy(&mut fx.vm, doomed).unwrap(), "freed handle must return Ok(true) in {mode:?}");
        assert_eq!(fx.vm.space.heap.committed_writes(), w0);
    }
}

/// Sol r2 finding 2 (MED): `TargetableAllegianceMap` refuses fixed-array `Pairs[2]` (which could hide live entries
/// in index 1 behind an empty index 0) with `VmError::Script` and zero writes.
#[test]
fn targetable_allegiance_map_fixed_array_pairs_refuses_script_error() {
    let mut fx = Fx::new(ParityMode::Off);
    let obj = PropKind::Object { class: fx.object_c };
    let objs = PropKind::Array(Box::new(obj));
    let sparse_s = reg_struct(
        &mut fx.vm.space,
        "Test.FixedArrSparse",
        vec![
            ("Elements", PropKind::Array(Box::new(PropKind::Int))),
            ("NumFreeIndices", PropKind::Int),
        ],
    );
    let set_s = reg_struct(
        &mut fx.vm.space,
        "Test.FixedArrSet",
        vec![("Elements", PropKind::Struct(sparse_s))],
    );
    let pairs_field = PropertyDecl::new(fx.vm.space.names.intern("Pairs"), PropKind::Struct(set_s)).with_array_dim(2);
    let bad_mm_s = fx
        .vm
        .space
        .classes
        .define_struct("Test.FixedArrMultiMap", None, vec![pairs_field])
        .unwrap();
    let bad_tl_c = reg_class(
        &mut fx.vm.space,
        "Test.FixedArrPairsTL",
        Some(fx.object_c),
        vec![
            ("FullTargetableList", objs, 1),
            ("TargetableAllegianceMap", PropKind::Struct(bad_mm_s), 1),
        ],
    );
    let (wg, _ec, _pm, _gfx, _tl) = fx.install_globals();
    let tl = fx.vm.instantiate(bad_tl_c, "FixedArrPairsTL").unwrap();
    // Populate Pairs[0] empty and Pairs[1] occupied to verify index 0 cannot mask index 1.
    let mut sparse_live = fx
        .vm
        .space
        .classes
        .struct_layout(sparse_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    sparse_live.fields[0] = Value::array(vec![Value::Int(7)]);
    sparse_live.fields[1] = Value::Int(0);
    let mut set_live = fx
        .vm
        .space
        .classes
        .struct_layout(set_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    set_live.fields[0] = Value::Struct(Rc::new(sparse_live));
    let mut mm_val = fx
        .vm
        .space
        .classes
        .struct_layout(bad_mm_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    mm_val.fields[1] = Value::Struct(Rc::new(set_live));
    fx.set(tl, "TargetableAllegianceMap", Value::Struct(Rc::new(mm_val)));
    fx.set(wg, "TheTargetableList", Value::Object(Some(tl)));

    let pawn = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_FixedPairs");
    let w0 = fx.vm.space.heap.committed_writes();
    match destroy(&mut fx.vm, pawn).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("Pairs") && message.contains("fixed array"), "{message}"),
        other => panic!("expected VmError::Script for fixed-array Pairs[2], got {other:?}"),
    }
    assert_eq!(fx.vm.space.heap.committed_writes(), w0);
    assert_eq!(fx.get(pawn, "bPendingDelete"), Value::Bool(false));
}

/// Sol r2 finding 3 (LOW): non-empty `FullTargetableList` returns `TARGETABLE_LIST_NOT_READ` before inspecting
/// `TargetableAllegianceMap`, so a malformed map (e.g. negative `NumFreeIndices`) cannot mask a definite `NotRead`.
#[test]
fn non_empty_full_targetable_list_refuses_not_read_before_malformed_allegiance_map() {
    let mut fx = Fx::new(ParityMode::Off);
    let (wg, _ec, _pm, _gfx, _tl) = fx.install_globals();
    let obj = PropKind::Object { class: fx.object_c };
    let objs = PropKind::Array(Box::new(obj));
    let sparse_s = reg_struct(
        &mut fx.vm.space,
        "Test.BadFreeSparse",
        vec![
            ("Elements", PropKind::Array(Box::new(PropKind::Int))),
            ("NumFreeIndices", PropKind::Int),
        ],
    );
    let tl_c = reg_class(
        &mut fx.vm.space,
        "Test.NonEmptyListBadMapTL",
        Some(fx.object_c),
        vec![
            ("FullTargetableList", objs, 1),
            ("TargetableAllegianceMap", PropKind::Struct(sparse_s), 1),
        ],
    );
    let tl = fx.vm.instantiate(tl_c, "NonEmptyListBadMapTL").unwrap();
    let entry = fx.place_actor(fx.willow_ai_pawn_c, "TargetEntry");
    fx.set(tl, "FullTargetableList", Value::array(vec![Value::Object(Some(entry))]));
    let mut bad_map = fx
        .vm
        .space
        .classes
        .struct_layout(sparse_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    bad_map.fields[1] = Value::Int(-1);
    fx.set(tl, "TargetableAllegianceMap", Value::Struct(Rc::new(bad_map)));
    fx.set(wg, "TheTargetableList", Value::Object(Some(tl)));

    let pawn = fx.place_actor(fx.willow_ai_pawn_c, "AIPawn_ListBeforeBadMap");
    let w0 = fx.vm.space.heap.committed_writes();
    match destroy(&mut fx.vm, pawn).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert_eq!(n.what, TARGETABLE_LIST_NOT_READ);
        }
        other => panic!("expected TARGETABLE_LIST_NOT_READ before malformed map check, got {other:?}"),
    }
    assert_eq!(fx.vm.space.heap.committed_writes(), w0);
    assert_eq!(fx.get(pawn, "bPendingDelete"), Value::Bool(false));
}
