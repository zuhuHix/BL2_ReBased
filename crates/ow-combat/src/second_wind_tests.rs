//! Synthetic unit tests for `second_wind` (PR #851, decision `2026-12-04-29`, §3 and §4 test oracles 6-9,
//! Hub rulings 1 and 2; AGENTS.md rule 9, invented values only). AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::{Missing, PARTIAL_WRITES_PREFIX};
use ow_core::{NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::{Actors, ROLE_AUTHORITY};
use ow_world::query::WorldQuery;

use super::*;

struct Fx {
    vm: Vm,
    fn_set_can_target: FuncId,
    fn_pawn_set_revive: FuncId,
    fn_pawn_get_revive: FuncId,
    fn_player_set_revive: FuncId,
    fn_player_get_revive: FuncId,
    fn_ai_set_revive: FuncId,
    fn_ai_get_revive: FuncId,
    fn_notify_instinct: FuncId,
    fn_display_sw: FuncId,
    fn_display_revive: FuncId,
    fn_inc_sw_stat: FuncId,
    fn_clear_pp: FuncId,
    cls_status_effect_src: ClassId,
    cls_melee_src: ClassId,
    st_weapon_def_data: StructId,
    st_kill_skill_duration: StructId,
    has_kill_skill: Rc<Cell<bool>>,
    has_kill_mutate: Rc<Cell<Option<(ObjRef, ow_object::ids::PropId)>>>,
    update_kill_calls: Rc<RefCell<Vec<bool>>>,
    update_kill_return: Rc<Cell<bool>>,
    update_kill_fail_notyet: Rc<Cell<bool>>,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn opt_decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    let mut d = decl(vm, name, kind);
    d.flags |= PropertyDecl::OPTIONAL;
    d
}

fn define_native_fn(
    vm: &mut Vm,
    owner: ClassId,
    path: &str,
    key: &str,
    params: Vec<PropertyDecl>,
    result: Option<PropertyDecl>,
) -> FuncId {
    let mut f = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
        .with_owner(owner)
        .with_params(params);
    if let Some(r) = result {
        f = f.with_result(r);
    }
    vm.declare_function(f).unwrap()
}

fn define_native_method(
    vm: &mut Vm,
    owner: ClassId,
    path: &str,
    method: &str,
    key: &str,
    params: Vec<PropertyDecl>,
    result: Option<PropertyDecl>,
) -> FuncId {
    let id = define_native_fn(vm, owner, path, key, params, result);
    vm.declare_method(owner, method, None, id).unwrap();
    id
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let cls_prop = PropKind::Class { meta: object };
    let iface_prop = PropKind::Interface { class: object };

    // ENetRole enum (ROLE_None=0, ROLE_SimulatedProxy=1, ROLE_AutonomousProxy=2, ROLE_Authority=3).
    let role_names = [
        vm.space.names.intern("ROLE_None"),
        vm.space.names.intern("ROLE_SimulatedProxy"),
        vm.space.names.intern("ROLE_AutonomousProxy"),
        vm.space.names.intern("ROLE_Authority"),
    ];
    let enet_role = vm.space.classes.define_enum("Engine.Actor.ENetRole", role_names.to_vec()).unwrap();

    // InstanceDataState structs (Engine.ComponentData, Engine.InstanceDataUnion, Engine.InstanceDataSet).
    let comp_data_fields = vec![decl(&mut vm, "Component", obj.clone())];
    let st_comp_data = vm
        .space
        .classes
        .define_struct("Engine.ComponentData", None, comp_data_fields)
        .unwrap();
    let union_fields = vec![
        decl(&mut vm, "Type", PropKind::Byte { enum_: None }),
        decl(&mut vm, "ComponentData", PropKind::Struct(st_comp_data)),
    ];
    let st_inst_union = vm
        .space
        .classes
        .define_struct("Engine.InstanceDataUnion", None, union_fields)
        .unwrap();
    let set_fields = vec![decl(
        &mut vm,
        "Data",
        PropKind::Array(Box::new(PropKind::Struct(st_inst_union))),
    )];
    let st_inst_set = vm
        .space
        .classes
        .define_struct("Engine.InstanceDataSet", None, set_fields)
        .unwrap();

    // Actor hierarchy.
    let actor_props = vec![
        decl(&mut vm, "bCanTarget", PropKind::Bool),
        decl(&mut vm, "bNetDirty", PropKind::Bool),
        decl(&mut vm, "Role", PropKind::Byte { enum_: Some(enet_role) }),
        decl(&mut vm, "WorldInfo", obj.clone()),
        decl(&mut vm, "Owner", obj.clone()),
        decl(&mut vm, "Instigator", obj.clone()),
    ];
    let actor = vm.space.classes.define(ACTOR_CLASS, Some(object), actor_props).unwrap();

    let pawn_props = vec![
        decl(&mut vm, "PlayerReplicationInfo", obj.clone()),
        decl(&mut vm, "Mesh", obj.clone()),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();

    let willow_pawn_props = vec![decl(&mut vm, "InstanceDataState", PropKind::Struct(st_inst_set))];
    let willow_pawn = vm
        .space
        .classes
        .define(WILLOW_PAWN_CLASS, Some(pawn), willow_pawn_props)
        .unwrap();

    let player_pawn_props = vec![decl(&mut vm, "UseInjuredDefinitionOverride", PropKind::Int)];
    let player_pawn = vm
        .space
        .classes
        .define(WILLOW_PLAYER_PAWN_CLASS, Some(willow_pawn), player_pawn_props)
        .unwrap();

    let ai_pawn_props = vec![
        decl(&mut vm, "RevivePct", PropKind::Float),
        decl(&mut vm, "PlayerMaster", obj.clone()),
    ];
    let ai_pawn = vm
        .space
        .classes
        .define(WILLOW_AI_PAWN_CLASS, Some(willow_pawn), ai_pawn_props)
        .unwrap();

    // PRI classes.
    let pri_base = vm
        .space
        .classes
        .define("Engine.PlayerReplicationInfo", Some(actor), vec![])
        .unwrap();
    let willow_pri_props = vec![decl(&mut vm, "RevivePct", PropKind::Float)];
    let willow_pri = vm
        .space
        .classes
        .define(WILLOW_PRI_CLASS, Some(pri_base), willow_pri_props)
        .unwrap();

    // WorldInfo, GameInfo, GlobalsDefinition, WillowGlobals.
    let wi_props = vec![decl(&mut vm, "Game", obj.clone())];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();

    let gi_props = vec![decl(&mut vm, "EffectiveNumPlayers", PropKind::Int)];
    vm.space.classes.define("Engine.GameInfo", Some(actor), gi_props).unwrap();

    let ksd_fields = vec![
        decl(&mut vm, "Players", PropKind::Int),
        decl(&mut vm, "Duration", PropKind::Float),
    ];
    let st_kill_skill_duration = vm
        .space
        .classes
        .define_struct("WillowGame.GlobalsDefinition.KillSkillDuration", None, ksd_fields)
        .unwrap();
    let gdef_props = vec![decl(
        &mut vm,
        "KillSkillDurationsPerPlayers",
        PropKind::Array(Box::new(PropKind::Struct(st_kill_skill_duration))),
    )];
    vm.space
        .classes
        .define("WillowGame.GlobalsDefinition", Some(object), gdef_props)
        .unwrap();

    let globals_props = vec![decl(&mut vm, "TheGlobalsDefinition", obj.clone())];
    vm.space
        .classes
        .define("WillowGame.WillowGlobals", Some(object), globals_props)
        .unwrap();

    // Controller and SkillTree classes.
    let pc_props = vec![
        decl(&mut vm, "KillSkillTimeRemaining", PropKind::Float),
        decl(&mut vm, "DurationOfLastKillSkillActivation", PropKind::Float),
        decl(&mut vm, "KillSkillDurationMultiplier", PropKind::FloatAttribute),
        decl(&mut vm, "PlayerSkillTree", obj.clone()),
    ];
    let willow_pc = vm
        .space
        .classes
        .define(WILLOW_PC_CLASS, Some(actor), pc_props)
        .unwrap();

    let tree_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let skill_tree = vm
        .space
        .classes
        .define(PLAYER_SKILL_TREE_CLASS, Some(object), tree_props)
        .unwrap();

    // Presentation / telemetry / LocalPlayer classes.
    let movie_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let movie = vm
        .space
        .classes
        .define(HUD_GFX_MOVIE_CLASS, Some(object), movie_props)
        .unwrap();

    let comp_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let actor_comp = vm
        .space
        .classes
        .define("Engine.ActorComponent", Some(object), comp_props)
        .unwrap();
    let prim_props = vec![decl(&mut vm, "bOwnerNoSee", PropKind::Bool)];
    vm.space
        .classes
        .define("Engine.PrimitiveComponent", Some(actor_comp), prim_props)
        .unwrap();

    let stats_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let stats = vm
        .space
        .classes
        .define(PLAYER_STATS_CLASS, Some(object), stats_props)
        .unwrap();

    let lp_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let local_player = vm
        .space
        .classes
        .define(LOCAL_PLAYER_CLASS, Some(object), lp_props)
        .unwrap();

    let cls_status_effect_src = vm
        .space
        .classes
        .define(STATUS_EFFECT_SOURCE_CLASS, Some(object), vec![])
        .unwrap();
    let cls_melee_src = vm
        .space
        .classes
        .define(MELEE_SOURCE_CLASS, Some(object), vec![])
        .unwrap();
    let dt_props = vec![decl(&mut vm, "DamageType", PropKind::Byte { enum_: None })];
    vm.space
        .classes
        .define(WILLOW_DAMAGE_TYPE_DEF_CLASS, Some(object), dt_props)
        .unwrap();
    let wt_def_props = vec![decl(&mut vm, "WeaponType", PropKind::Byte { enum_: None })];
    vm.space
        .classes
        .define("WillowGame.WeaponTypeDefinition", Some(object), wt_def_props)
        .unwrap();
    let st_weapon_def_data_fields = vec![decl(&mut vm, "WeaponTypeDefinition", obj.clone())];
    let st_weapon_def_data = vm
        .space
        .classes
        .define_struct("WillowGame.WillowWeapon.WeaponDefinitionData", None, st_weapon_def_data_fields)
        .unwrap();
    let weapon_props = vec![decl(&mut vm, "DefinitionData", PropKind::Struct(st_weapon_def_data))];
    let willow_weapon = vm
        .space
        .classes
        .define(WILLOW_WEAPON_CLASS, Some(actor), weapon_props)
        .unwrap();
    vm.space
        .classes
        .define(WILLOW_VEHICLE_WEAPON_CLASS, Some(willow_weapon), vec![])
        .unwrap();
    vm.space
        .classes
        .define(WILLOW_TURRET_WEAPON_CLASS, Some(willow_weapon), vec![])
        .unwrap();
    let proj_def_props = vec![decl(&mut vm, "ProjectileType", PropKind::Byte { enum_: None })];
    vm.space
        .classes
        .define("WillowGame.ProjectileDefinition", Some(object), proj_def_props)
        .unwrap();
    let engine_proj = vm
        .space
        .classes
        .define(ENGINE_PROJECTILE_CLASS, Some(actor), vec![])
        .unwrap();
    let wproj_props = vec![
        decl(&mut vm, "Definition", obj.clone()),
        decl(&mut vm, "GearLikenessActor", obj.clone()),
    ];
    vm.space
        .classes
        .define(WILLOW_PROJECTILE_CLASS, Some(engine_proj), wproj_props)
        .unwrap();
    vm.space
        .classes
        .define(ENGINE_VEHICLE_CLASS, Some(pawn), vec![])
        .unwrap();
    vm.space
        .classes
        .define(WILLOW_DAMAGE_AREA_CLASS, Some(actor), vec![])
        .unwrap();
    let toy_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    vm.space.classes.define("Test.ToyAsset", Some(object), toy_props).unwrap();

    // Malformed classes for strict declaration checks (array_dim > 1, wrong kind).
    let arr_target = vec![decl(&mut vm, "bCanTarget", PropKind::Bool).with_array_dim(2)];
    vm.space
        .classes
        .define("Test.ArrayCanTargetActor", Some(actor), arr_target)
        .unwrap();
    let arr_revive = vec![decl(&mut vm, "RevivePct", PropKind::Float).with_array_dim(2)];
    vm.space
        .classes
        .define("Test.ArrayRevivePRI", Some(willow_pri), arr_revive)
        .unwrap();
    let arr_rem = vec![decl(&mut vm, "KillSkillTimeRemaining", PropKind::Float).with_array_dim(2)];
    vm.space
        .classes
        .define("Test.ArrayKillRemPC", Some(willow_pc), arr_rem)
        .unwrap();
    let bad_inst = vec![decl(&mut vm, "InstanceDataState", PropKind::Int)];
    vm.space
        .classes
        .define("Test.IntInstanceDataPawn", Some(willow_pawn), bad_inst)
        .unwrap();

    // Declare all 14 native methods.
    let p = vec![decl(&mut vm, "bCanTargetIn", PropKind::Bool)];
    let fn_set_can_target = define_native_method(
        &mut vm,
        actor,
        ACTOR_SET_CAN_TARGET,
        "SetCanTarget",
        "Actor.SetCanTarget(bool)",
        p,
        None,
    );

    let p = vec![decl(&mut vm, "NewRevivePct", PropKind::Float)];
    let fn_pawn_set_revive = define_native_method(
        &mut vm,
        willow_pawn,
        PAWN_SET_REVIVE_PCT,
        "SetRevivePct",
        "WillowPawn.SetRevivePct(float)",
        p,
        None,
    );
    let r = Some(decl(&mut vm, "ReturnValue", PropKind::Float));
    let fn_pawn_get_revive = define_native_method(
        &mut vm,
        willow_pawn,
        PAWN_GET_REVIVE_PCT,
        "GetRevivePct",
        "WillowPawn.GetRevivePct()",
        vec![],
        r,
    );

    let p = vec![decl(&mut vm, "NewRevivePct", PropKind::Float)];
    let fn_player_set_revive = define_native_fn(
        &mut vm,
        player_pawn,
        PLAYER_PAWN_SET_REVIVE_PCT,
        "WillowPlayerPawn.SetRevivePct(float)",
        p,
        None,
    );
    let r = Some(decl(&mut vm, "ReturnValue", PropKind::Float));
    let fn_player_get_revive = define_native_fn(
        &mut vm,
        player_pawn,
        PLAYER_PAWN_GET_REVIVE_PCT,
        "WillowPlayerPawn.GetRevivePct()",
        vec![],
        r,
    );

    let p = vec![decl(&mut vm, "NewRevivePct", PropKind::Float)];
    let fn_ai_set_revive = define_native_fn(
        &mut vm,
        ai_pawn,
        AI_PAWN_SET_REVIVE_PCT,
        "WillowAIPawn.SetRevivePct(float)",
        p,
        None,
    );
    let r = Some(decl(&mut vm, "ReturnValue", PropKind::Float));
    let fn_ai_get_revive = define_native_fn(
        &mut vm,
        ai_pawn,
        AI_PAWN_GET_REVIVE_PCT,
        "WillowAIPawn.GetRevivePct()",
        vec![],
        r,
    );

    let p = vec![decl(&mut vm, "SkillAction", PropKind::Byte { enum_: None })];
    let fn_notify_instinct = define_native_method(
        &mut vm,
        willow_pc,
        NOTIFY_INSTINCT_SKILL_ACTION,
        "NotifyInstinctSkillAction",
        "WillowPlayerController.NotifyInstinctSkillAction(byte)",
        p,
        None,
    );

    let fn_display_sw = define_native_method(
        &mut vm,
        movie,
        DISPLAY_SECOND_WIND,
        "DisplaySecondWind",
        "WillowHUDGFxMovie.DisplaySecondWind()",
        vec![],
        None,
    );
    let p = vec![
        decl(&mut vm, "ReviveDef", obj.clone()),
        opt_decl(&mut vm, "OtherPRI", obj.clone()),
        opt_decl(&mut vm, "bIsOtherEventParticipant", PropKind::Bool),
    ];
    let fn_display_revive = define_native_method(
        &mut vm,
        movie,
        DISPLAY_GENERIC_REVIVE,
        "DisplayGenericRevive",
        "WillowHUDGFxMovie.DisplayGenericRevive(object,object,bool)",
        p,
        None,
    );

    let p = vec![
        opt_decl(&mut vm, "DamageType", cls_prop),
        opt_decl(&mut vm, "DamageTypeDefinition", obj.clone()),
        opt_decl(&mut vm, "DamageCauser", iface_prop),
    ];
    let fn_inc_sw_stat = define_native_method(
        &mut vm,
        stats,
        INCREMENT_PLAYER_SECOND_WIND_STAT,
        "IncrementPlayerSecondWindStat",
        "WillowPlayerStats.IncrementPlayerSecondWindStat(class,object,interface)",
        p,
        None,
    );

    let p = vec![opt_decl(&mut vm, "BlendOutTime", PropKind::Float)];
    let fn_clear_pp = define_native_method(
        &mut vm,
        local_player,
        CLEAR_POST_PROCESS_SETTINGS_OVERRIDE,
        "ClearPostProcessSettingsOverride",
        "LocalPlayer.ClearPostProcessSettingsOverride(float)",
        p,
        None,
    );

    // Mock methods on PlayerSkillTree and WillowPlayerController used by NotifyInstinctSkillAction.
    let has_kill_skill = Rc::new(Cell::new(false));
    let has_kill_mutate: Rc<Cell<Option<(ObjRef, ow_object::ids::PropId)>>> = Rc::new(Cell::new(None));
    let has_kill_clone = has_kill_skill.clone();
    let has_kill_mutate_clone = has_kill_mutate.clone();
    let p = vec![decl(&mut vm, "SkillType", PropKind::Byte { enum_: None })];
    let r = Some(decl(&mut vm, "ReturnValue", PropKind::Bool));
    let fn_has_trained = define_native_method(
        &mut vm,
        skill_tree,
        "WillowGame.PlayerSkillTree.HasTrainedASkillOfType",
        "HasTrainedASkillOfType",
        "PlayerSkillTree.HasTrainedASkillOfType(byte)",
        p,
        r,
    );
    vm.register_native_for(
        fn_has_trained,
        Rc::new(move |c: &mut NativeCall<'_>| {
            assert_eq!(c.arg(0)?, &Value::Byte(SKILL_TYPE_KILL));
            if let Some((target, prop)) = has_kill_mutate_clone.get() {
                c.vm.space.write(target, PropAddr::scalar(prop), Value::Bool(true))?;
            }
            Ok(Value::Bool(has_kill_clone.get()))
        }),
    )
    .unwrap();

    let update_kill_calls = Rc::new(RefCell::new(Vec::new()));
    let update_kill_return = Rc::new(Cell::new(true));
    let update_kill_fail_notyet = Rc::new(Cell::new(false));
    let calls_clone = update_kill_calls.clone();
    let ret_clone = update_kill_return.clone();
    let fail_clone = update_kill_fail_notyet.clone();
    let p = vec![decl(&mut vm, "bEnable", PropKind::Bool)];
    let r = Some(decl(&mut vm, "ReturnValue", PropKind::Bool));
    let fn_update_kill = define_native_method(
        &mut vm,
        willow_pc,
        "WillowGame.WillowPlayerController.UpdateKillSkills",
        "UpdateKillSkills",
        "WillowPlayerController.UpdateKillSkills(bool)",
        p,
        r,
    );
    vm.register_native_for(
        fn_update_kill,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let Value::Bool(b) = *c.arg(0)? else {
                panic!("expected bool arg");
            };
            calls_clone.borrow_mut().push(b);
            if fail_clone.get() {
                return Err(NotYet::not_read("synthetic UpdateKillSkills stop", RECORD).into());
            }
            Ok(Value::Bool(ret_clone.get()))
        }),
    )
    .unwrap();

    Fx {
        vm,
        fn_set_can_target,
        fn_pawn_set_revive,
        fn_pawn_get_revive,
        fn_player_set_revive,
        fn_player_get_revive,
        fn_ai_set_revive,
        fn_ai_get_revive,
        fn_notify_instinct,
        fn_display_sw,
        fn_display_revive,
        fn_inc_sw_stat,
        fn_clear_pp,
        cls_status_effect_src,
        cls_melee_src,
        st_weapon_def_data,
        st_kill_skill_duration,
        has_kill_skill,
        has_kill_mutate,
        update_kill_calls,
        update_kill_return,
        update_kill_fail_notyet,
    }
}

fn fx() -> Fx {
    let mut x = fx_in(ParityMode::Off);
    register(&mut x.vm).unwrap();
    x
}

impl Fx {
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }

    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm
            .space
            .alloc_stand_in(c, "Lazy", Origin::Default { class: c })
            .unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    fn marks(&self) -> (u64, u64, u64, u64, usize) {
        let vm = &self.vm;
        (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
            vm.log.len(),
        )
    }

    fn install_globals(&mut self, durations: Vec<f32>) -> (ObjRef, ObjRef) {
        let globals = self.make("WillowGame.WillowGlobals");
        let gdef = self.make("WillowGame.GlobalsDefinition");
        let arr: Vec<Value> = durations
            .into_iter()
            .enumerate()
            .map(|(i, d)| {
                Value::Struct(Rc::new(StructValue {
                    ty: self.st_kill_skill_duration,
                    fields: vec![Value::Int((i + 1) as i32), Value::Float(d)],
                }))
            })
            .collect();
        self.set(gdef, "KillSkillDurationsPerPlayers", Value::Array(Rc::new(arr)));
        self.set(globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));
        let mut q = WorldQuery::new();
        q.set_globals(globals);
        self.vm.add_service(q).unwrap();
        (globals, gdef)
    }

    fn make_weapon_with_type(&mut self, weapon_type: u8) -> ObjRef {
        let wt_def = self.make("WillowGame.WeaponTypeDefinition");
        self.set(wt_def, "WeaponType", Value::Byte(weapon_type));
        let weapon = self.make(WILLOW_WEAPON_CLASS);
        let def_data = Value::Struct(Rc::new(StructValue {
            ty: self.st_weapon_def_data,
            fields: vec![Value::Object(Some(wt_def))],
        }));
        self.set(weapon, "DefinitionData", def_data);
        weapon
    }

    fn install_world_info(&mut self, effective_players: i32) -> (ObjRef, ObjRef) {
        let wi = self.make("Engine.WorldInfo");
        let game = self.make("Engine.GameInfo");
        self.set(game, "EffectiveNumPlayers", Value::Int(effective_players));
        self.set(wi, "Game", Value::Object(Some(game)));
        let actor_cls = self.vm.space.classes.by_path(ACTOR_CLASS).unwrap();
        let actors = self.vm.add_service(Actors::new(actor_cls)).unwrap();
        actors.borrow_mut().place_world_info(wi).unwrap();
        (wi, game)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Registration, duplicate-key safety, and Reference invariance
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn all_keys_are_unique_and_register_idempotently_in_off() {
    use ow_vm::api::NativePack;

    let unique: BTreeSet<&str> = ALL_KEYS.into_iter().collect();
    assert_eq!(unique.len(), ALL_KEYS.len());

    // Register crate::hit::Pack ALONE (no direct second_wind::register first) and prove all 14 keys bind in Off
    // and execute second_wind's strict Off implementations (not the old lenient Reference stand-ins).
    let mut x = fx_in(ParityMode::Off);
    for path in ALL_KEYS {
        let id = x.vm.find_function(path).unwrap();
        assert!(!x.vm.is_bound(id), "{path} must start unbound before hit::Pack");
    }
    crate::hit::Pack.register(&mut x.vm).unwrap();
    for path in ALL_KEYS {
        let id = x.vm.find_function(path).unwrap();
        assert!(x.vm.is_bound(id), "hit::Pack alone must bind {path} in Off");
    }
    // Idempotent re-registration succeeds cleanly (keep-existing / first-wins).
    register(&mut x.vm).unwrap();

    // Prove strict Off implementations are the active bindings (not down.rs / hit.rs lenient stand-ins):
    let actor = x.make(ACTOR_CLASS);
    let err = x.vm.call(x.fn_set_can_target, Some(actor), vec![Value::Int(1)]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "Off SetCanTarget must reject non-bool: {err:?}");

    let player = x.make(WILLOW_PLAYER_PAWN_CLASS);
    let err = x.vm.call(x.fn_player_set_revive, Some(player), vec![Value::Float(f32::NAN)]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "Off SetRevivePct must reject NaN: {err:?}");

    let not_pc = x.make("Test.ToyAsset");
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(not_pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(
        matches!(err, VmError::Script { .. }),
        "Off NotifyInstinctSkillAction must run strict preflight, not no-op: {err:?}"
    );

    // Reference mode: hit::Pack binds the 6 old lenient stand-ins and leaves the 8 new Off-only keys unbound.
    let mut r = fx_in(ParityMode::Reference);
    crate::hit::Pack.register(&mut r.vm).unwrap();
    let old_ref_keys: BTreeSet<&str> = [
        ACTOR_SET_CAN_TARGET,
        PAWN_SET_REVIVE_PCT,
        PAWN_GET_REVIVE_PCT,
        PLAYER_PAWN_SET_REVIVE_PCT,
        PLAYER_PAWN_GET_REVIVE_PCT,
        NOTIFY_INSTINCT_SKILL_ACTION,
    ]
    .into_iter()
    .collect();
    for path in ALL_KEYS {
        let id = r.vm.find_function(path).unwrap();
        let expected = old_ref_keys.contains(path);
        assert_eq!(r.vm.is_bound(id), expected, "Reference hit::Pack binding for {path}");
    }
    let ref_not_pc = r.make("Test.ToyAsset");
    assert_eq!(
        r.vm.call(r.fn_notify_instinct, Some(ref_not_pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
            .unwrap()
            .ret,
        Value::None,
        "Reference NotifyInstinctSkillAction stays the lenient no-op"
    );
}

#[test]
fn reference_mode_binds_nothing_and_refuses_headless_opt_in() {
    let mut x = fx_in(ParityMode::Reference);
    register(&mut x.vm).unwrap();
    for path in ALL_KEYS {
        let id = x.vm.find_function(path).unwrap();
        assert!(!x.vm.is_bound(id), "{path} must remain unbound in Reference");
    }
    let before = x.marks();
    let err = enable_headless_second_wind_presentation_no_op(&mut x.vm).unwrap_err();
    assert!(matches!(err, VmError::Registration { .. }), "{err:?}");
    assert_eq!(x.marks(), before);
}

#[test]
fn enable_headless_opt_in_logs_once_and_refuses_twice() {
    let mut x = fx();
    assert!(x.vm.log.is_empty());
    enable_headless_second_wind_presentation_no_op(&mut x.vm).unwrap();
    assert_eq!(x.vm.log.len(), 1);
    assert_eq!(x.vm.log[0], HEADLESS_SECOND_WIND_INPUT);
    let err = enable_headless_second_wind_presentation_no_op(&mut x.vm).unwrap_err();
    assert!(matches!(err, VmError::Registration { .. }), "{err:?}");
    assert_eq!(x.vm.log.len(), 1);
}

// ---------------------------------------------------------------------------------------------------------------
// Test oracle 6: Actor.SetCanTarget
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle6_set_can_target_toggles_without_extra_mutations() {
    let mut x = fx();
    for cls in [ACTOR_CLASS, WILLOW_PAWN_CLASS, WILLOW_PLAYER_PAWN_CLASS, WILLOW_AI_PAWN_CLASS] {
        let actor = x.make(cls);
        let before_writes = x.vm.space.heap.committed_writes();
        let before_log = x.vm.log.len();

        x.vm.call(x.fn_set_can_target, Some(actor), vec![Value::Bool(true)])
            .unwrap();
        assert_eq!(x.get(actor, "bCanTarget"), Value::Bool(true));
        assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(false));
        assert_eq!(x.vm.space.heap.committed_writes(), before_writes + 1);
        assert_eq!(x.vm.log.len(), before_log);

        x.vm.call(x.fn_set_can_target, Some(actor), vec![Value::Bool(false)])
            .unwrap();
        assert_eq!(x.get(actor, "bCanTarget"), Value::Bool(false));
        assert_eq!(x.get(actor, "bNetDirty"), Value::Bool(false));
        assert_eq!(x.vm.space.heap.committed_writes(), before_writes + 2);
        assert_eq!(x.vm.log.len(), before_log);
    }
}

#[test]
fn oracle6_set_can_target_refuses_mistyped_receiver_and_bad_decls_write_free() {
    let mut x = fx();
    let not_actor = x.make("Test.ToyAsset");
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_set_can_target, Some(not_actor), vec![Value::Bool(true)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // Non-bool argument -> VmError::Script, 0 writes.
    let actor = x.make(ACTOR_CLASS);
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_set_can_target, Some(actor), vec![Value::Int(1)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // Unloaded receiver -> typed NotRead, 0 writes.
    let lazy_actor = x.lazy(ACTOR_CLASS);
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_set_can_target, Some(lazy_actor), vec![Value::Bool(true)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);

    // array_dim > 1 bCanTarget -> VmError::Script, 0 writes.
    let bad_actor = x.make("Test.ArrayCanTargetActor");
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_set_can_target, Some(bad_actor), vec![Value::Bool(true)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);
}

// ---------------------------------------------------------------------------------------------------------------
// Test oracle 7: WillowPawn / WillowPlayerPawn / WillowAIPawn SetRevivePct & GetRevivePct
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle7_revive_pct_base_player_and_ai_pawns() {
    let mut x = fx();
    // Base WillowPawn: returns 0.0 / no-op.
    let base = x.make(WILLOW_PAWN_CLASS);
    let before = x.marks();
    assert_eq!(
        x.vm.call(x.fn_pawn_get_revive, Some(base), vec![]).unwrap().ret,
        Value::Float(0.0)
    );
    x.vm.call(x.fn_pawn_set_revive, Some(base), vec![Value::Float(0.75)])
        .unwrap();
    assert_eq!(
        x.vm.call(x.fn_pawn_get_revive, Some(base), vec![]).unwrap().ret,
        Value::Float(0.0)
    );
    assert_eq!(x.marks(), before);

    // WillowPlayerPawn without PRI or with non-Willow PRI -> 0.0 / no-op.
    let player = x.make(WILLOW_PLAYER_PAWN_CLASS);
    x.set(player, "Role", Value::Byte(ROLE_AUTHORITY));
    let before = x.marks();
    assert_eq!(
        x.vm.call(x.fn_player_get_revive, Some(player), vec![]).unwrap().ret,
        Value::Float(0.0)
    );
    x.vm.call(x.fn_player_set_revive, Some(player), vec![Value::Float(0.4)])
        .unwrap();
    assert_eq!(x.marks(), before);

    let plain_pri = x.make("Engine.PlayerReplicationInfo");
    x.set(player, "PlayerReplicationInfo", Value::Object(Some(plain_pri)));
    let before = x.marks();
    assert_eq!(
        x.vm.call(x.fn_player_get_revive, Some(player), vec![]).unwrap().ret,
        Value::Float(0.0)
    );
    x.vm.call(x.fn_player_set_revive, Some(player), vec![Value::Float(0.4)])
        .unwrap();
    assert_eq!(x.marks(), before);

    // WillowPlayerPawn with WillowPlayerReplicationInfo.
    let wpri = x.make(WILLOW_PRI_CLASS);
    x.set(wpri, "RevivePct", Value::Float(0.25));
    x.set(player, "PlayerReplicationInfo", Value::Object(Some(wpri)));
    assert_eq!(
        x.vm.call(x.fn_player_get_revive, Some(player), vec![]).unwrap().ret,
        Value::Float(0.25)
    );

    // Second Wind exit (-1.0) and non-increasing writes NEVER trigger upward dialog even with headless opt-in OFF.
    x.vm.call(x.fn_player_set_revive, Some(player), vec![Value::Float(-1.0)])
        .unwrap();
    assert_eq!(x.get(wpri, "RevivePct"), Value::Float(-1.0));
    assert_eq!(
        x.vm.call(x.fn_pawn_get_revive, Some(player), vec![]).unwrap().ret,
        Value::Float(-1.0)
    );
    x.vm.call(x.fn_player_set_revive, Some(player), vec![Value::Float(-1.0)])
        .unwrap();
    assert_eq!(x.get(wpri, "RevivePct"), Value::Float(-1.0));

    // MED-3: authority upward crossing (new_pct > old_pct) refuses write-free with typed NotRead when headless OFF
    // (threshold/dialog fields are unread in #851 §3.2.2).
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_player_set_revive, Some(player), vec![Value::Float(0.25)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);
    assert_eq!(x.get(wpri, "RevivePct"), Value::Float(-1.0));

    // Non-authority upward crossing commits without triggering dialog even when headless OFF.
    x.set(player, "Role", Value::Byte(1)); // ROLE_SimulatedProxy
    x.vm.call(x.fn_player_set_revive, Some(player), vec![Value::Float(0.6)])
        .unwrap();
    assert_eq!(x.get(wpri, "RevivePct"), Value::Float(0.6));

    // Authority upward crossing with headless opt-in ON: logs Ruling 1 stand-in (noting unread threshold) AND commits.
    x.set(player, "Role", Value::Byte(ROLE_AUTHORITY));
    x.set(wpri, "RevivePct", Value::Float(0.2));
    enable_headless_second_wind_presentation_no_op(&mut x.vm).unwrap();
    let log_before = x.vm.log.len();
    x.vm.call(x.fn_player_set_revive, Some(player), vec![Value::Float(0.55)])
        .unwrap();
    assert_eq!(x.get(wpri, "RevivePct"), Value::Float(0.55));
    assert_eq!(x.vm.log.len(), log_before + 1);
    assert_eq!(x.vm.log[log_before], SET_REVIVE_PCT_DIALOG_HEADLESS_LINE);
    assert!(x.vm.log[log_before].contains("UNVERIFIED: threshold field unread in #851 §3.2.2"));

    // WillowAIPawn: reads/writes its own RevivePct (UNVERIFIED fitted) via both base and AI paths.
    let ai = x.make(WILLOW_AI_PAWN_CLASS);
    x.vm.call(x.fn_ai_set_revive, Some(ai), vec![Value::Float(0.35)])
        .unwrap();
    assert_eq!(x.get(ai, "RevivePct"), Value::Float(0.35));
    assert_eq!(
        x.vm.call(x.fn_ai_get_revive, Some(ai), vec![]).unwrap().ret,
        Value::Float(0.35)
    );
    x.vm.call(x.fn_pawn_set_revive, Some(ai), vec![Value::Float(0.85)])
        .unwrap();
    assert_eq!(
        x.vm.call(x.fn_pawn_get_revive, Some(ai), vec![]).unwrap().ret,
        Value::Float(0.85)
    );
}

#[test]
fn oracle7_revive_pct_preflight_refuses_nan_mistyped_unloaded_and_array_decls() {
    let mut x = fx();
    let player = x.make(WILLOW_PLAYER_PAWN_CLASS);
    let ai = x.make(WILLOW_AI_PAWN_CLASS);

    // Non-finite floats rejected write-free.
    for bad_f in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let before = x.marks();
        let err = x
            .vm
            .call(x.fn_player_set_revive, Some(player), vec![Value::Float(bad_f)])
            .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "{err:?}");
        assert_eq!(x.marks(), before);
    }

    // Mistyped receivers on override paths rejected write-free.
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_player_set_revive, Some(ai), vec![Value::Float(0.1)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    let err = x
        .vm
        .call(x.fn_ai_set_revive, Some(player), vec![Value::Float(0.1)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // Unloaded PRI -> typed NotRead, 0 writes.
    let lazy_pri = x.lazy(WILLOW_PRI_CLASS);
    x.set(player, "PlayerReplicationInfo", Value::Object(Some(lazy_pri)));
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_player_set_revive, Some(player), vec![Value::Float(0.1)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);

    // Array-dim RevivePct on a WillowPlayerReplicationInfo subclass -> VmError::Script, 0 writes.
    let arr_pri = x.make("Test.ArrayRevivePRI");
    x.set(player, "PlayerReplicationInfo", Value::Object(Some(arr_pri)));
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_player_set_revive, Some(player), vec![Value::Float(0.1)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // Non-finite stored RevivePct on AI pawn -> VmError::Script on GetRevivePct, 0 writes.
    x.set(ai, "RevivePct", Value::Float(f32::NAN));
    let before = x.marks();
    let err = x.vm.call(x.fn_ai_get_revive, Some(ai), vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);
}

// ---------------------------------------------------------------------------------------------------------------
// Test oracle 8: WillowPlayerController.NotifyInstinctSkillAction
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle8_notify_instinct_non_kill_action_is_write_free_noop() {
    let mut x = fx();
    x.install_globals(vec![7.0, 8.0, 9.0, 10.0]);
    x.install_world_info(1);
    let pc = x.make(WILLOW_PC_CLASS);
    let tree = x.make(PLAYER_SKILL_TREE_CLASS);
    x.set(pc, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.5));
    x.has_kill_skill.set(true);

    for action in [0u8, 1, 3, 255] {
        let before = x.marks();
        x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(action)])
            .unwrap();
        assert_eq!(x.marks(), before);
        assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(0.0));
        assert_eq!(x.get(pc, "bNetDirty"), Value::Bool(false));
        assert!(x.update_kill_calls.borrow().is_empty());
    }
}

#[test]
fn oracle8_notify_instinct_no_kill_skill_zeroes_and_deactivates_only_when_positive() {
    let mut x = fx();
    let pc = x.make(WILLOW_PC_CLASS);
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.0));
    x.set(pc, "KillSkillTimeRemaining", Value::Float(0.0));
    x.set(pc, "bNetDirty", Value::Bool(false));

    // old_remaining <= 0.0 and PlayerSkillTree == None: sets remaining=0, bNetDirty=true, does NOT call UpdateKillSkills.
    x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(0.0));
    assert_eq!(x.get(pc, "bNetDirty"), Value::Bool(true));
    assert!(x.update_kill_calls.borrow().is_empty());

    // old_remaining > 0.0 and tree reports no Kill skills: zeroes remaining, calls UpdateKillSkills(false), sets bNetDirty.
    let tree = x.make(PLAYER_SKILL_TREE_CLASS);
    x.has_kill_skill.set(false);
    x.set(pc, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(pc, "KillSkillTimeRemaining", Value::Float(4.2));
    x.set(pc, "bNetDirty", Value::Bool(false));
    x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(0.0));
    assert_eq!(x.get(pc, "bNetDirty"), Value::Bool(true));
    assert_eq!(*x.update_kill_calls.borrow(), vec![false]);
}

#[test]
fn oracle8_notify_instinct_activates_refreshes_and_rolls_back_kill_skills() {
    let mut x = fx();
    x.install_globals(vec![7.0, 8.0, 9.0, 10.0]);
    let (_wi, game) = x.install_world_info(3);
    let pc = x.make(WILLOW_PC_CLASS);
    let tree = x.make(PLAYER_SKILL_TREE_CLASS);
    x.set(pc, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.25));
    x.has_kill_skill.set(true);
    x.update_kill_return.set(true);

    // 1. Fresh activation from 0.0 with 3 players: 9.0 * 1.25 = 11.25.
    x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(11.25));
    assert_eq!(x.get(pc, "DurationOfLastKillSkillActivation"), Value::Float(11.25));
    assert_eq!(x.get(pc, "bNetDirty"), Value::Bool(true));
    assert_eq!(*x.update_kill_calls.borrow(), vec![true]);

    // 2. Refresh while running (old_remaining > 0.0): changes EffectiveNumPlayers -> 1 (7.0 * 1.25 = 8.75),
    //    leaves DurationOfLastKillSkillActivation at 11.25, does NOT call UpdateKillSkills again.
    x.set(game, "EffectiveNumPlayers", Value::Int(1));
    x.set(pc, "bNetDirty", Value::Bool(false));
    x.update_kill_calls.borrow_mut().clear();
    x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(8.75));
    assert_eq!(x.get(pc, "DurationOfLastKillSkillActivation"), Value::Float(11.25));
    assert_eq!(x.get(pc, "bNetDirty"), Value::Bool(true));
    assert!(x.update_kill_calls.borrow().is_empty());

    // 3. Rollback when UpdateKillSkills(true) returns false: sets DurationOfLastKillSkillActivation, rolls back
    //    KillSkillTimeRemaining to 0.0, and sets bNetDirty = true.
    x.set(pc, "KillSkillTimeRemaining", Value::Float(0.0));
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(2.0));
    x.set(pc, "bNetDirty", Value::Bool(false));
    x.update_kill_return.set(false);
    x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(x.get(pc, "DurationOfLastKillSkillActivation"), Value::Float(14.0));
    assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(0.0));
    assert_eq!(x.get(pc, "bNetDirty"), Value::Bool(true));
    assert_eq!(*x.update_kill_calls.borrow(), vec![true]);

    // 4. Out-of-range EffectiveNumPlayers (e.g. 0 or 9) -> base duration 0.0 cleanly.
    x.set(game, "EffectiveNumPlayers", Value::Int(9));
    x.update_kill_return.set(true);
    x.update_kill_calls.borrow_mut().clear();
    x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(0.0));
    assert_eq!(x.get(pc, "DurationOfLastKillSkillActivation"), Value::Float(0.0));
    assert_eq!(*x.update_kill_calls.borrow(), vec![true]);
}

#[test]
fn oracle8_notify_instinct_preflight_and_partial_writes_prefix() {
    let mut x = fx();
    x.install_globals(vec![7.0]);
    x.install_world_info(1);

    // Mistyped receiver -> VmError::Script, 0 writes.
    let actor = x.make(ACTOR_CLASS);
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(actor), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // Array-dim KillSkillTimeRemaining: non-kill action (0) skips kill-skill fields; ISA_KilledEnemy -> VmError::Script, 0 writes.
    let bad_pc = x.make("Test.ArrayKillRemPC");
    let before = x.marks();
    x.vm.call(x.fn_notify_instinct, Some(bad_pc), vec![Value::Byte(0)]).unwrap();
    assert_eq!(x.marks(), before);
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(bad_pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // Unloaded PlayerSkillTree -> NotRead, 0 writes.
    let pc = x.make(WILLOW_PC_CLASS);
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.0));
    let lazy_tree = x.lazy(PLAYER_SKILL_TREE_CLASS);
    x.set(pc, "PlayerSkillTree", Value::Object(Some(lazy_tree)));
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);

    // Non-finite multiplier -> VmError::Script, 0 writes.
    let tree = x.make(PLAYER_SKILL_TREE_CLASS);
    x.has_kill_skill.set(true);
    x.set(pc, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(f32::INFINITY));
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // UpdateKillSkills failing with NotYet after writes -> carries PARTIAL_WRITES_PREFIX.
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.0));
    x.update_kill_fail_notyet.set(true);
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.starts_with(PARTIAL_WRITES_PREFIX), "{}", n.what);
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Test oracle 9: Presentation & telemetry stand-ins + LocalPlayer NotRead
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle9_presentation_and_telemetry_stand_ins_gate_and_log() {
    let mut x = fx();
    let movie = x.make(HUD_GFX_MOVIE_CLASS);
    let revive_def = x.make("Test.ToyAsset");
    let pri = x.make(WILLOW_PRI_CLASS);
    let player_pawn = x.make(WILLOW_PLAYER_PAWN_CLASS);
    let stats = x.make(PLAYER_STATS_CLASS);
    let dt_def = x.make(WILLOW_DAMAGE_TYPE_DEF_CLASS);
    x.set(dt_def, "DamageType", Value::Byte(2)); // Shock
    let dt_other = x.make(WILLOW_DAMAGE_TYPE_DEF_CLASS);
    x.set(dt_other, "DamageType", Value::Byte(7)); // non-1/2/4 element -> silent no-op
    let pistol = x.make_weapon_with_type(0); // WT_Pistol -> 1
    let smg = x.make_weapon_with_type(2); // WT_SMG -> 5
    let ar = x.make_weapon_with_type(4); // WT_AssaultRifle -> 3
    let launcher = x.make_weapon_with_type(5); // WT_RocketLauncher -> 12
    let veh = x.make(ENGINE_VEHICLE_CLASS);
    let veh_wpn = x.make(WILLOW_VEHICLE_WEAPON_CLASS);
    let turret_wpn = x.make(WILLOW_TURRET_WEAPON_CLASS);
    let minion = x.make(WILLOW_AI_PAWN_CLASS);
    x.set(minion, "PlayerMaster", Value::Object(Some(player_pawn)));
    let frag_def = x.make("WillowGame.ProjectileDefinition");
    x.set(frag_def, "ProjectileType", Value::Byte(1)); // Frag grenade -> 6
    let frag_proj = x.make(WILLOW_PROJECTILE_CLASS);
    x.set(frag_proj, "Instigator", Value::Object(Some(player_pawn)));
    x.set(frag_proj, "Definition", Value::Object(Some(frag_def)));
    let lp = x.make(LOCAL_PLAYER_CLASS);

    // Clean no-op paths with headless opt-in OFF:
    // IncrementPlayerSecondWindStat non-incrementing cases (status elements other than 1/2/4,
    // missing status def, Unknown=0, Vehicle=8, VehicleWeapon=9, Melee=10, Turret/minion=11) are silent no-ops
    // even with headless opt-in OFF!
    let before = x.marks();
    for args in [
        vec![Value::Class(Some(x.cls_status_effect_src)), Value::Object(Some(dt_other)), Value::Interface(None)],
        vec![Value::Class(Some(x.cls_status_effect_src)), Value::Object(None), Value::Interface(None)],
        vec![Value::Class(None), Value::Object(None), Value::Interface(None)],
        vec![Value::Class(None), Value::Object(None), Value::Interface(Some(veh))],
        vec![Value::Class(None), Value::Object(None), Value::Interface(Some(veh_wpn))],
        vec![Value::Class(Some(x.cls_melee_src)), Value::Object(None), Value::Interface(Some(pistol))],
        vec![Value::Class(None), Value::Object(None), Value::Interface(Some(turret_wpn))],
        vec![Value::Class(None), Value::Object(None), Value::Interface(Some(minion))],
    ] {
        x.vm.call(x.fn_inc_sw_stat, Some(stats), args).unwrap();
    }
    assert_eq!(x.marks(), before);

    // With headless opt-in OFF: all 3 second_wind stand-ins refuse write-free with typed NotPorted.
    let before = x.marks();
    for res in [
        x.vm.call(x.fn_display_sw, Some(movie), vec![]),
        x.vm.call(
            x.fn_display_revive,
            Some(movie),
            vec![Value::Object(Some(revive_def)), Value::Object(Some(pri)), Value::Bool(true)],
        ),
        x.vm.call(
            x.fn_inc_sw_stat,
            Some(stats),
            vec![
                Value::Class(Some(x.cls_status_effect_src)),
                Value::Object(Some(dt_def)),
                Value::Interface(Some(pistol)),
            ],
        ),
    ] {
        let err = res.unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    }
    assert_eq!(x.marks(), before);

    // LocalPlayer.ClearPostProcessSettingsOverride is typed NotRead when opt-in is OFF.
    let err = x
        .vm
        .call(x.fn_clear_pp, Some(lp), vec![Value::Float(0.25)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);

    // Enable explicit headless opt-in: all 3 stand-ins log labelled UNVERIFIED harness-input lines and no-op.
    enable_headless_second_wind_presentation_no_op(&mut x.vm).unwrap();
    let writes_before = x.vm.space.heap.committed_writes();

    x.vm.call(x.fn_display_sw, Some(movie), vec![]).unwrap();
    assert_eq!(x.vm.log.last().unwrap(), DISPLAY_SECOND_WIND_HEADLESS_LINE);

    x.vm.call(
        x.fn_display_revive,
        Some(movie),
        vec![Value::Object(Some(revive_def)), Value::Object(Some(pri)), Value::Bool(false)],
    )
    .unwrap();
    assert_eq!(x.vm.log.last().unwrap(), DISPLAY_GENERIC_REVIVE_HEADLESS_LINE);

    x.vm.call(
        x.fn_inc_sw_stat,
        Some(stats),
        vec![
            Value::Class(Some(x.cls_status_effect_src)),
            Value::Object(Some(dt_def)),
            Value::Interface(None),
        ],
    )
    .unwrap();
    let stat_line = x.vm.log.last().unwrap();
    assert!(stat_line.starts_with(INCREMENT_SECOND_WIND_STAT_HEADLESS_PREFIX), "{stat_line}");
    assert!(stat_line.contains("status_effect:shock") && stat_line.contains("UNVERIFIED"), "{stat_line}");

    // MED-4: verify #851 §2.3 weapon-type (incl. SMG=5 / AssaultRifle=3 swap), frag grenade, and launcher categories;
    // and verify Melee / non-1,2,4 status element produce ZERO log lines even with opt-in ON.
    for (causer, want) in [
        (pistol, "causer:pistol"),
        (smg, "causer:smg"),
        (ar, "causer:assault_rifle"),
        (launcher, "causer:launcher"),
        (frag_proj, "causer:frag_grenade"),
    ] {
        x.vm.call(
            x.fn_inc_sw_stat,
            Some(stats),
            vec![Value::Class(None), Value::Object(None), Value::Interface(Some(causer))],
        )
        .unwrap();
        assert!(x.vm.log.last().unwrap().contains(want), "expected {want} in {:?}", x.vm.log.last());
    }
    let log_before_silent = x.vm.log.len();
    x.vm.call(
        x.fn_inc_sw_stat,
        Some(stats),
        vec![Value::Class(Some(x.cls_melee_src)), Value::Object(None), Value::Interface(None)],
    )
    .unwrap();
    x.vm.call(
        x.fn_inc_sw_stat,
        Some(stats),
        vec![
            Value::Class(Some(x.cls_status_effect_src)),
            Value::Object(Some(dt_other)),
            Value::Interface(None),
        ],
    )
    .unwrap();
    assert_eq!(x.vm.log.len(), log_before_silent, "non-incrementing stats must be silent no-ops");

    assert_eq!(x.vm.space.heap.committed_writes(), writes_before);

    // LocalPlayer.ClearPostProcessSettingsOverride MUST stay typed NotRead even with headless opt-in ON!
    let log_before = x.vm.log.len();
    let err = x
        .vm
        .call(x.fn_clear_pp, Some(lp), vec![Value::Float(0.5)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.vm.log.len(), log_before);
}

#[test]
fn oracle9_stand_ins_and_local_player_preflight_refuse_mistyped_and_unloaded() {
    let mut x = fx();
    enable_headless_second_wind_presentation_no_op(&mut x.vm).unwrap();
    let toy = x.make("Test.ToyAsset");

    // Mistyped receivers -> VmError::Script, 0 log growth.
    let before = x.marks();
    for res in [
        x.vm.call(x.fn_display_sw, Some(toy), vec![]),
        x.vm.call(x.fn_display_revive, Some(toy), vec![Value::Object(None)]),
        x.vm.call(x.fn_inc_sw_stat, Some(toy), vec![]),
        x.vm.call(x.fn_clear_pp, Some(toy), vec![]),
    ] {
        let err = res.unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    }
    assert_eq!(x.marks(), before);

    // Non-finite BlendOutTime on LocalPlayer -> VmError::Script, 0 writes.
    let lp = x.make(LOCAL_PLAYER_CLASS);
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_clear_pp, Some(lp), vec![Value::Float(f32::NAN)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(x.marks(), before);

    // Unloaded LocalPlayer -> NotRead, 0 writes.
    let lazy_lp = x.lazy(LOCAL_PLAYER_CLASS);
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_clear_pp, Some(lazy_lp), vec![Value::Float(0.1)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);

    // Unloaded ReviveDef and DamageCauser -> NotRead, 0 writes.
    let movie = x.make(HUD_GFX_MOVIE_CLASS);
    let lazy_def = x.lazy("Test.ToyAsset");
    let before = x.marks();
    let err = x
        .vm
        .call(x.fn_display_revive, Some(movie), vec![Value::Object(Some(lazy_def))])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);

    let stats = x.make(PLAYER_STATS_CLASS);
    let lazy_causer = x.lazy(WILLOW_WEAPON_CLASS);
    let before = x.marks();
    let err = x
        .vm
        .call(
            x.fn_inc_sw_stat,
            Some(stats),
            vec![Value::Class(None), Value::Object(None), Value::Interface(Some(lazy_causer))],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);
}

#[test]
fn oracle8_notify_instinct_worldinfo_and_globals_fallbacks() {
    // 1. No WorldInfo / Actors -> EffectiveNumPlayers falls back to 1 (index 0: 7.0 * 1.5 = 10.5).
    let mut x = fx();
    x.install_globals(vec![7.0, 8.0, 9.0, 10.0]);
    let pc = x.make(WILLOW_PC_CLASS);
    let tree = x.make(PLAYER_SKILL_TREE_CLASS);
    x.set(pc, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.5));
    x.has_kill_skill.set(true);
    x.vm.call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(x.get(pc, "KillSkillTimeRemaining"), Value::Float(10.5));
    assert_eq!(x.get(pc, "DurationOfLastKillSkillActivation"), Value::Float(10.5));

    // 2. No WorldQuery / GlobalsDefinition -> base_duration falls back to 0.0 cleanly.
    let mut y = fx();
    let pc2 = y.make(WILLOW_PC_CLASS);
    let tree2 = y.make(PLAYER_SKILL_TREE_CLASS);
    y.set(pc2, "PlayerSkillTree", Value::Object(Some(tree2)));
    y.set(pc2, "KillSkillDurationMultiplier", Value::Float(2.0));
    y.has_kill_skill.set(true);
    y.vm.call(y.fn_notify_instinct, Some(pc2), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap();
    assert_eq!(y.get(pc2, "KillSkillTimeRemaining"), Value::Float(0.0));
    assert_eq!(y.get(pc2, "DurationOfLastKillSkillActivation"), Value::Float(0.0));
    assert_eq!(y.get(pc2, "bNetDirty"), Value::Bool(true));
    assert_eq!(*y.update_kill_calls.borrow(), vec![true]);
}

#[test]
fn hit_pack_off_registration_has_zero_native_shadows() {
    use ow_vm::api::NativePack;
    let mut x = fx_in(ParityMode::Off);
    x.vm.audit_native_shadows();
    crate::hit::Pack.register(&mut x.vm).unwrap();
    let shadows = x.vm.native_shadows();
    assert!(shadows.is_empty(), "expected zero native shadows, got {shadows:?}");
}

#[test]
fn r2_non_kill_action_skips_kill_skill_fields_and_respects_enum_resolution() {
    // Bare WillowPlayerController without kill-skill fields passes ISA_FriendWentDown (10) and non-kill actions
    // with 0 writes, while custom ISA_KilledEnemy enum index (7) enters kill-skill preflight.
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let obj_cls = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let bare_pc_cls = vm
        .space
        .classes
        .define(WILLOW_PC_CLASS, Some(obj_cls), vec![])
        .unwrap();
    let e_names = vec![
        vm.space.names.intern("ISA_Zero"),
        vm.space.names.intern("ISA_One"),
        vm.space.names.intern("ISA_Two"),
        vm.space.names.intern("ISA_Three"),
        vm.space.names.intern("ISA_Four"),
        vm.space.names.intern("ISA_Five"),
        vm.space.names.intern("ISA_Six"),
        vm.space.names.intern("ISA_KilledEnemy"),
    ];
    let eid = vm
        .space
        .classes
        .define_enum("WillowGame.WillowPlayerController.EInstinctSkillActions", e_names)
        .unwrap();
    let p_action = decl(&mut vm, "Action", PropKind::Byte { enum_: Some(eid) });
    let f = define_native_method(
        &mut vm,
        bare_pc_cls,
        NOTIFY_INSTINCT_SKILL_ACTION,
        "NotifyInstinctSkillAction",
        "WillowPlayerController.NotifyInstinctSkillAction(byte)",
        vec![p_action],
        None,
    );
    register(&mut vm).unwrap();
    let bare_pc = vm.space.alloc(bare_pc_cls, "BarePC", None, Origin::Runtime).unwrap();
    let w0 = vm.space.heap.committed_writes();
    // Action 10 (ISA_FriendWentDown) and action 2 (not ISA_KilledEnemy in this custom enum) are immediate no-ops.
    for non_kill in [0u8, 2, 10] {
        assert_eq!(vm.call(f, Some(bare_pc), vec![Value::Byte(non_kill)]).unwrap().ret, Value::None);
    }
    assert_eq!(vm.space.heap.committed_writes(), w0);
    // Custom enum value 7 (ISA_KilledEnemy) enters kill-skill preflight and rejects missing fields write-free.
    let err = vm.call(f, Some(bare_pc), vec![Value::Byte(7)]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "custom ISA_KilledEnemy must enter preflight: {err:?}");
    assert_eq!(vm.space.heap.committed_writes(), w0);
}

#[test]
fn r2_has_trained_override_mutation_marks_subsequent_not_yet_after_partial_writes() {
    let mut x = fx();
    // Install an unloaded globals object so kill_skill_base_duration refuses with NotRead after HasTrainedASkillOfType.
    let lazy_globals = x.lazy("WillowGame.WillowGlobals");
    let mut q = WorldQuery::new();
    q.set_globals(lazy_globals);
    x.vm.add_service(q).unwrap();

    let pc = x.make(WILLOW_PC_CLASS);
    let tree = x.make(PLAYER_SKILL_TREE_CLASS);
    let actor = x.make(ACTOR_CLASS);
    let actor_cls = x.vm.space.heap.get(actor).unwrap().class;
    let p_target = x.vm.space.prop(actor_cls, "bCanTarget").unwrap();
    x.has_kill_skill.set(true);
    x.has_kill_mutate.set(Some((actor, p_target)));
    x.set(pc, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.0));
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.what.starts_with(PARTIAL_WRITES_PREFIX)),
        "mutation inside HasTrainedASkillOfType must mark later NotYet after_partial_writes: {err:?}"
    );
}

#[test]
fn r2_kill_skill_duration_validates_struct_identity_and_row_players_slot() {
    // 1. Selected row with wrong struct ty or missing/mistyped Players slot is rejected with VmError::Script.
    let mut x = fx();
    let (globals, gdef) = x.install_globals(vec![7.0]);
    let pc = x.make(WILLOW_PC_CLASS);
    let tree = x.make(PLAYER_SKILL_TREE_CLASS);
    x.set(pc, "PlayerSkillTree", Value::Object(Some(tree)));
    x.set(pc, "KillSkillDurationMultiplier", Value::Float(1.0));
    x.has_kill_skill.set(true);

    let gdef_cls = x.vm.space.heap.get(gdef).unwrap().class;
    let p_arr = x.vm.space.prop(gdef_cls, "KillSkillDurationsPerPlayers").unwrap();

    // 1a. Missing Players slot (truncated struct fields injected directly into slot).
    let truncated = Value::Struct(Rc::new(StructValue {
        ty: x.st_kill_skill_duration,
        fields: vec![],
    }));
    *x.vm.space.slot_mut(gdef, PropAddr::scalar(p_arr)).unwrap() = Value::Array(Rc::new(vec![truncated]));
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "truncated row must error: {err:?}");

    // 1b. Mistyped Players slot (Float instead of Int).
    let bad_players = Value::Struct(Rc::new(StructValue {
        ty: x.st_kill_skill_duration,
        fields: vec![Value::Float(1.0), Value::Float(7.0)],
    }));
    *x.vm.space.slot_mut(gdef, PropAddr::scalar(p_arr)).unwrap() = Value::Array(Rc::new(vec![bad_players]));
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "non-int Players slot must error: {err:?}");

    // 1c. Row with a different struct type id (same field layout, wrong struct identity).
    let wrong_fields = vec![
        decl(&mut x.vm, "Players", PropKind::Int),
        decl(&mut x.vm, "Duration", PropKind::Float),
    ];
    let wrong_sid = x
        .vm
        .space
        .classes
        .define_struct("Test.FakeKillSkillDuration", None, wrong_fields)
        .unwrap();
    let wrong_row = Value::Struct(Rc::new(StructValue {
        ty: wrong_sid,
        fields: vec![Value::Int(1), Value::Float(7.0)],
    }));
    *x.vm.space.slot_mut(gdef, PropAddr::scalar(p_arr)).unwrap() = Value::Array(Rc::new(vec![wrong_row]));
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "wrong row struct ty must error: {err:?}");

    // 2. Declared array element struct with wrong struct identity (not WillowGame.GlobalsDefinition.KillSkillDuration).
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let bad_gdef_props = vec![decl(
        &mut x.vm,
        "KillSkillDurationsPerPlayers",
        PropKind::Array(Box::new(PropKind::Struct(wrong_sid))),
    )];
    let bad_gdef_cls = x
        .vm
        .space
        .classes
        .define("Test.BadGlobalsDef", Some(obj_cls), bad_gdef_props)
        .unwrap();
    let bad_gdef = x.vm.space.alloc(bad_gdef_cls, "BadGDef", None, Origin::Runtime).unwrap();
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(bad_gdef)));
    let err = x
        .vm
        .call(x.fn_notify_instinct, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "wrong declared struct identity must error: {err:?}");
}

#[test]
fn r2_non_actor_damage_causer_interface_refuses_write_free_with_not_read() {
    let mut x = fx();
    let stats = x.make(PLAYER_STATS_CLASS);
    let non_actor = x.make("Test.ToyAsset");
    let before = x.marks();
    let err = x
        .vm
        .call(
            x.fn_inc_sw_stat,
            Some(stats),
            vec![Value::Class(None), Value::Object(None), Value::Interface(Some(non_actor))],
        )
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
        "non-Actor DamageCauser interface must refuse with NotRead, not silently map to Unknown: {err:?}"
    );
    assert_eq!(x.marks(), before);
}

#[test]
fn residency_only_on_dereference_in_display_generic_revive_and_second_wind_stat() {
    let mut x = fx();
    let movie = x.make(HUD_GFX_MOVIE_CLASS);
    let stats = x.make(PLAYER_STATS_CLASS);
    let dt_shock = x.make(WILLOW_DAMAGE_TYPE_DEF_CLASS);
    x.set(dt_shock, "DamageType", Value::Byte(2)); // Shock
    let pistol = x.make_weapon_with_type(0);
    let lazy_pri = x.lazy(WILLOW_PRI_CLASS);
    let lazy_def = x.lazy(WILLOW_DAMAGE_TYPE_DEF_CLASS);
    let lazy_causer = x.lazy(WILLOW_WEAPON_CLASS);

    // 1. DisplayGenericRevive with ReviveDef == None is a silent no-op even with headless opt-in OFF
    //    and an unloaded OtherPRI (native skips Flash and never dereferences OtherPRI).
    let before = x.marks();
    x.vm.call(
        x.fn_display_revive,
        Some(movie),
        vec![Value::Object(None), Value::Object(Some(lazy_pri)), Value::Bool(false)],
    )
    .unwrap();
    assert_eq!(x.marks(), before);

    // 2. IncrementPlayerSecondWindStat with headless opt-in ON:
    enable_headless_second_wind_presentation_no_op(&mut x.vm).unwrap();
    let log_before = x.vm.log.len();
    // 2a. DisplayGenericRevive with ReviveDef == None still produces zero log lines and ignores unloaded OtherPRI.
    x.vm.call(
        x.fn_display_revive,
        Some(movie),
        vec![Value::Object(None), Value::Object(Some(lazy_pri)), Value::Bool(true)],
    )
    .unwrap();
    assert_eq!(x.vm.log.len(), log_before);

    // 2b. Status-effect kill inspects DamageTypeDef ONLY, ignoring an unloaded DamageCauser.
    x.vm.call(
        x.fn_inc_sw_stat,
        Some(stats),
        vec![
            Value::Class(Some(x.cls_status_effect_src)),
            Value::Object(Some(dt_shock)),
            Value::Interface(Some(lazy_causer)),
        ],
    )
    .unwrap();
    assert!(x.vm.log.last().unwrap().contains("status_effect:shock"));

    // 2c. Status-effect kill with unloaded DamageTypeDef DOES refuse NotRead write-free.
    let before = x.marks();
    let err = x
        .vm
        .call(
            x.fn_inc_sw_stat,
            Some(stats),
            vec![
                Value::Class(Some(x.cls_status_effect_src)),
                Value::Object(Some(lazy_def)),
                Value::Interface(None),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(x.marks(), before);

    // 2d. Non-status-effect weapon kill inspects DamageCauser ONLY, ignoring an unloaded DamageTypeDef.
    x.vm.call(
        x.fn_inc_sw_stat,
        Some(stats),
        vec![Value::Class(None), Value::Object(Some(lazy_def)), Value::Interface(Some(pistol))],
    )
    .unwrap();
    assert!(x.vm.log.last().unwrap().contains("causer:pistol"));
}

#[test]
fn r3_notify_instinct_update_kill_skills_call_entry_refusal_makes_zero_writes() {
    fn build_minimal(
        declare_update_kill: impl FnOnce(&mut Vm, ClassId),
    ) -> (Vm, FuncId, ObjRef, ClassId, Rc<Cell<bool>>, Rc<Cell<Option<(ObjRef, ow_object::ids::PropId)>>>) {
        let mut vm = Vm::new(
            ObjectSpace::new(),
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let obj_cls = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let obj = PropKind::Object { class: obj_cls };
        let actor_props = vec![
            decl(&mut vm, "bCanTarget", PropKind::Bool),
            decl(&mut vm, "bNetDirty", PropKind::Bool),
        ];
        let actor_cls = vm.space.classes.define(ACTOR_CLASS, Some(obj_cls), actor_props).unwrap();
        let pc_props = vec![
            decl(&mut vm, "KillSkillTimeRemaining", PropKind::Float),
            decl(&mut vm, "DurationOfLastKillSkillActivation", PropKind::Float),
            decl(&mut vm, "KillSkillDurationMultiplier", PropKind::Float),
            decl(&mut vm, "PlayerSkillTree", obj.clone()),
        ];
        let pc_cls = vm.space.classes.define(WILLOW_PC_CLASS, Some(actor_cls), pc_props).unwrap();
        let tree_cls = vm
            .space
            .classes
            .define(PLAYER_SKILL_TREE_CLASS, Some(obj_cls), vec![])
            .unwrap();

        let p_action = decl(&mut vm, "Action", PropKind::Byte { enum_: None });
        let fn_notify = define_native_method(
            &mut vm,
            pc_cls,
            NOTIFY_INSTINCT_SKILL_ACTION,
            "NotifyInstinctSkillAction",
            "WillowPlayerController.NotifyInstinctSkillAction(byte)",
            vec![p_action],
            None,
        );
        let p_type = decl(&mut vm, "SkillType", PropKind::Byte { enum_: None });
        let r_bool = decl(&mut vm, "ReturnValue", PropKind::Bool);
        let fn_has_trained = define_native_method(
            &mut vm,
            tree_cls,
            "WillowGame.PlayerSkillTree.HasTrainedASkillOfType",
            "HasTrainedASkillOfType",
            "PlayerSkillTree.HasTrainedASkillOfType(byte)",
            vec![p_type],
            Some(r_bool),
        );
        let has_kill = Rc::new(Cell::new(true));
        let mutate: Rc<Cell<Option<(ObjRef, ow_object::ids::PropId)>>> = Rc::new(Cell::new(None));
        let hk = has_kill.clone();
        let mut_cell = mutate.clone();
        vm.register_native_for(
            fn_has_trained,
            Rc::new(move |c: &mut NativeCall<'_>| {
                if let Some((target, prop)) = mut_cell.take() {
                    c.vm.space.write(target, PropAddr::scalar(prop), Value::Bool(true))?;
                }
                Ok(Value::Bool(hk.get()))
            }),
        )
        .unwrap();

        declare_update_kill(&mut vm, pc_cls);
        register(&mut vm).unwrap();

        let pc = vm.space.alloc(pc_cls, "TestPC", None, Origin::Runtime).unwrap();
        let tree = vm.space.alloc(tree_cls, "TestTree", None, Origin::Runtime).unwrap();
        let p_tree = vm.space.prop(pc_cls, "PlayerSkillTree").unwrap();
        let p_mult = vm.space.prop(pc_cls, "KillSkillDurationMultiplier").unwrap();
        vm.space.write(pc, PropAddr::scalar(p_tree), Value::Object(Some(tree))).unwrap();
        vm.space.write(pc, PropAddr::scalar(p_mult), Value::Float(1.5)).unwrap();
        (vm, fn_notify, pc, actor_cls, has_kill, mutate)
    }

    let get = |vm: &Vm, obj: ObjRef, name: &str| {
        let cls = vm.space.heap.get(obj).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
    };
    let set = |vm: &mut Vm, obj: ObjRef, name: &str, val: Value| {
        let cls = vm.space.heap.get(obj).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(obj, PropAddr::scalar(p), val).unwrap();
    };

    // 1. Incompatible UpdateKillSkills parameter list (0 params instead of 1 Bool):
    //    `vm.check_call` rejects BEFORE any controller write on BOTH fresh activation (true) and clearing (false).
    {
        let (mut vm, fn_notify, pc, _actor_cls, has_kill, _mutate) = build_minimal(|vm, pc_cls| {
            let ret = decl(vm, "ReturnValue", PropKind::Bool);
            let f = define_native_method(
                vm,
                pc_cls,
                "WillowGame.WillowPlayerController.UpdateKillSkills",
                "UpdateKillSkills",
                "WillowPlayerController.UpdateKillSkills()",
                vec![],
                Some(ret),
            );
            vm.register_native_for(f, Rc::new(|_| Ok(Value::Bool(true)))).unwrap();
        });

        // 1a. Fresh activation path (`has_kill == true`, `old_remaining == 0.0`): rejects write-free.
        has_kill.set(true);
        let w0 = vm.space.heap.committed_writes();
        let err = vm
            .call(fn_notify, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
            .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "0-param UpdateKillSkills must error: {err:?}");
        assert_eq!(vm.space.heap.committed_writes(), w0);
        assert_eq!(get(&vm, pc, "KillSkillTimeRemaining"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "DurationOfLastKillSkillActivation"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "bNetDirty"), Value::Bool(false));

        // 1b. Clearing path (`has_kill == false`, `old_remaining > 0.0`): rejects write-free.
        has_kill.set(false);
        set(&mut vm, pc, "KillSkillTimeRemaining", Value::Float(4.5));
        set(&mut vm, pc, "bNetDirty", Value::Bool(false));
        let w1 = vm.space.heap.committed_writes();
        let err = vm
            .call(fn_notify, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
            .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "0-param UpdateKillSkills(false) must error: {err:?}");
        assert_eq!(vm.space.heap.committed_writes(), w1);
        assert_eq!(get(&vm, pc, "KillSkillTimeRemaining"), Value::Float(4.5));
        assert_eq!(get(&vm, pc, "bNetDirty"), Value::Bool(false));
    }

    // 2. Hand-declared script UpdateKillSkills (no bytecode -> unusable at call entry):
    //    rejects with NotPorted BEFORE any controller writes (unprefixed when HasTrainedASkillOfType is read-only;
    //    prefixed via counted_prefix when HasTrainedASkillOfType mutated state first, still with zero controller writes).
    {
        let (mut vm, fn_notify, pc, actor_cls, has_kill, mutate) = build_minimal(|vm, pc_cls| {
            let p_activate = decl(vm, "bActivate", PropKind::Bool);
            let p_ret = decl(vm, "ReturnValue", PropKind::Bool);
            let f = vm
                .declare_function(
                    FunctionDecl::script(
                        ObjectPath::parse("WillowGame.WillowPlayerController.UpdateKillSkills").unwrap(),
                    )
                    .with_owner(pc_cls)
                    .with_params(vec![p_activate])
                    .with_result(p_ret),
                )
                .unwrap();
            vm.declare_method(pc_cls, "UpdateKillSkills", None, f).unwrap();
        });

        // 2a. Read-only HasTrainedASkillOfType -> clean NotPorted, zero writes, no partial-writes prefix.
        has_kill.set(true);
        let w0 = vm.space.heap.committed_writes();
        let err = vm
            .call(fn_notify, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
            .unwrap_err();
        match err {
            VmError::NotYet(ref n) => {
                assert_eq!(n.missing, Missing::NotPorted);
                assert!(!n.what.starts_with(PARTIAL_WRITES_PREFIX), "unexpected prefix: {}", n.what);
            }
            other => panic!("expected NotPorted for bytecode-less UpdateKillSkills, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), w0);
        assert_eq!(get(&vm, pc, "KillSkillTimeRemaining"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "DurationOfLastKillSkillActivation"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "bNetDirty"), Value::Bool(false));

        // 2b. Mutating HasTrainedASkillOfType override -> still zero controller writes, counted_prefix marks NotPorted.
        let actor = vm.space.alloc(actor_cls, "SideActor", None, Origin::Runtime).unwrap();
        let p_target = vm.space.prop(actor_cls, "bCanTarget").unwrap();
        mutate.set(Some((actor, p_target)));
        let err = vm
            .call(fn_notify, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
            .unwrap_err();
        match err {
            VmError::NotYet(ref n) => {
                assert_eq!(n.missing, Missing::NotPorted);
                assert!(n.what.starts_with(PARTIAL_WRITES_PREFIX), "expected prefix: {}", n.what);
            }
            other => panic!("expected prefixed NotPorted, got {other:?}"),
        }
        assert_eq!(get(&vm, pc, "KillSkillTimeRemaining"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "DurationOfLastKillSkillActivation"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "bNetDirty"), Value::Bool(false));
    }

    // 3. Sol r4 finding 1: hand-declared script UpdateKillSkills (no package bytecode) WITH a host override
    //    registered via `Vm::override_script` passes `check_call` and runs the override.
    // 4. Sol r4 finding 2: when `HasTrainedASkillOfType` consumes the last permitted VM step (`step_limit = 2`),
    //    `check_call` refuses `UpdateKillSkills` with `VmError::StepLimit` BEFORE any controller timer writes.
    {
        let override_calls: Rc<RefCell<Vec<bool>>> = Rc::new(RefCell::new(Vec::new()));
        let calls_ref = override_calls.clone();
        let (mut vm, fn_notify, pc, _actor_cls, has_kill, _mutate) = build_minimal(move |vm, pc_cls| {
            let p_activate = decl(vm, "bActivate", PropKind::Bool);
            let p_ret = decl(vm, "ReturnValue", PropKind::Bool);
            let f = vm
                .declare_function(
                    FunctionDecl::script(
                        ObjectPath::parse("WillowGame.WillowPlayerController.UpdateKillSkills").unwrap(),
                    )
                    .with_owner(pc_cls)
                    .with_params(vec![p_activate])
                    .with_result(p_ret),
                )
                .unwrap();
            vm.declare_method(pc_cls, "UpdateKillSkills", None, f).unwrap();
            let calls = calls_ref.clone();
            vm.override_script(
                "WillowGame.WillowPlayerController.UpdateKillSkills",
                Rc::new(move |c: &mut NativeCall<'_>| {
                    let flag = matches!(c.arg(0)?, Value::Bool(true));
                    calls.borrow_mut().push(flag);
                    Ok(Value::Bool(true))
                }),
            )
            .unwrap();
        });

        // 3. Host override on bytecode-less script UpdateKillSkills succeeds and invokes the override.
        has_kill.set(true);
        vm.call(fn_notify, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
            .unwrap();
        assert_eq!(*override_calls.borrow(), vec![true]);
        assert_eq!(get(&vm, pc, "bNetDirty"), Value::Bool(true));

        // 4. Reset controller fields and cap step_limit = 2 (step 1: NotifyInstinctSkillAction,
        //    step 2: HasTrainedASkillOfType -> 0 steps left for UpdateKillSkills).
        override_calls.borrow_mut().clear();
        set(&mut vm, pc, "KillSkillTimeRemaining", Value::Float(0.0));
        set(&mut vm, pc, "DurationOfLastKillSkillActivation", Value::Float(0.0));
        set(&mut vm, pc, "bNetDirty", Value::Bool(false));
        vm.limits.step_limit = 2;
        let before_writes = vm.space.heap.committed_writes();
        let err = vm
            .call(fn_notify, Some(pc), vec![Value::Byte(ISA_KILLED_ENEMY)])
            .unwrap_err();
        assert_eq!(err, VmError::StepLimit);
        assert_eq!(vm.space.heap.committed_writes(), before_writes, "zero controller writes on StepLimit");
        assert!(override_calls.borrow().is_empty(), "UpdateKillSkills override must not run on StepLimit");
        assert_eq!(get(&vm, pc, "KillSkillTimeRemaining"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "DurationOfLastKillSkillActivation"), Value::Float(0.0));
        assert_eq!(get(&vm, pc, "bNetDirty"), Value::Bool(false));
    }
}
