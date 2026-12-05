//! Synthetic tests for `l3_death_tail` (`#843`, `#841` section 3, `NATIVE_AI_MELEE.md`, `NATIVE_AI_AWARENESS.md`;
//! UNVERIFIED in the running game).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::reflect::{ClassBodySpec, class_body};
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT_PKG: AtomicU32 = AtomicU32::new(0);
const INTERFACE_FLAGS: u32 = 2 | 0x4000;
const NATIVE_FN_FLAGS: u32 = 0x400 | 0x20000;

fn real_class(t: &mut ScriptToy, name: &str, super_ref: i32, within: i32, flags: u32, table: &[i32]) -> i32 {
    let at = t.p.next_export();
    let spec = ClassBodySpec {
        flags,
        interfaces: table.iter().map(|&c| (c, 0)).collect(),
        ..ClassBodySpec::new(super_ref, within, at + 1)
    };
    let body = class_body(&mut t.p, &spec);
    let mut export = Export::new(0, name, body);
    export.super_ = super_ref;
    assert_eq!(t.p.add_export_with(export), at);
    let mut default = ints(&[0]);
    default.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(at, &format!("Default__{name}"), default));
    at
}

struct Toy {
    vm: Vm,
    object: ClassId,
    pawn: ClassId,
    gbx_pawn: ClassId,
    willow_pawn: ClassId,
    player_pawn: ClassId,
    ai_pawn: ClassId,
    vehicle: ClassId,
    ai_balance: ClassId,
    dt_cls: ClassId,
    status_def_cls: ClassId,
    status_comp_cls: ClassId,
    death_def_cls: ClassId,
    body_cls: ClassId,
    gbx_mind: ClassId,
    willow_mind: ClassId,
    willow_ai_comp: ClassId,
    ai_def_cls: ClassId,
    world_info_cls: ClassId,
    vec_struct: StructId,
    ai_tree_data_struct: StructId,
    bal_state_struct: StructId,
    status_entry_struct: StructId,
    tech_death_struct: StructId,
    current_state_struct: StructId,
    health: Rc<Cell<f32>>,
    max_health: Rc<Cell<f32>>,
}

impl Toy {
    fn new(mode: ParityMode) -> Self {
        let mut space = ObjectSpace::new();
        let object = space.classes.define("Core.Object", None, vec![]).unwrap();
        let obj = PropKind::Object { class: object };
        let objs = PropKind::Array(Box::new(obj.clone()));
        let decl = |names: &mut ow_object::names::NameTable, name: &str, kind: PropKind| {
            PropertyDecl::new(names.intern(name), kind)
        };
        let def_st = |space: &mut ObjectSpace, path: &str, fields: Vec<(&str, PropKind)>| -> StructId {
            let props = fields.into_iter().map(|(n, k)| decl(&mut space.names, n, k)).collect();
            space.classes.define_struct(path, None, props).unwrap()
        };

        let bal_state_struct = def_st(
            &mut space,
            "WillowGame.WillowAIPawn.BalanceDefinitionState",
            vec![("BalanceDefinition", obj.clone())],
        );
        let status_entry_struct = def_st(
            &mut space,
            "WillowGame.StatusEffectsComponent.StatusEffectData",
            vec![("StatusEffectDefinition", obj.clone())],
        );
        let tech_death_struct = def_st(
            &mut space,
            "WillowGame.BodyClassDeathDefinition.TechDeathData",
            vec![("DamageTypeTriggers", objs.clone())],
        );
        let current_state_struct = def_st(
            &mut space,
            "GearboxFramework.AIComponent.CurrentStateData",
            vec![("State", obj.clone())],
        );
        let vec_struct = def_st(
            &mut space,
            "Core.Object.Vector",
            vec![("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
        );
        let dmg_loc_struct = def_st(
            &mut space,
            "WillowGame.WillowAIPawn.DamageLocationData",
            vec![("Time", PropKind::Float), ("Location", PropKind::Struct(vec_struct))],
        );
        let iai_iface = space.classes.define("GearboxFramework.IAIInterface", Some(object), vec![]).unwrap();
        let _ = space.classes.mark_native(iai_iface);
        let ai_tree_data_struct = def_st(
            &mut space,
            "GearboxFramework.AIComponent.AITreeData",
            vec![
                ("AI", PropKind::Interface { class: iai_iface }),
                ("Resource", obj.clone()),
                ("NextTimedRun", PropKind::Float),
                ("NextTimedFail", PropKind::Float),
                ("Action", obj.clone()),
            ],
        );

        let mut def_cls = |path: &str, sup: ClassId, fields: Vec<(&str, PropKind)>, native: bool| -> ClassId {
            let props = fields.into_iter().map(|(n, k)| decl(&mut space.names, n, k)).collect();
            let id = space.classes.define(path, Some(sup), props).unwrap();
            if native {
                let _ = space.classes.mark_native(id);
            }
            id
        };

        let actor = def_cls(
            "Engine.Actor",
            object,
            vec![
                ("bDeleteMe", PropKind::Bool),
                ("bPendingDelete", PropKind::Bool),
                ("WorldInfo", obj.clone()),
                ("Location", PropKind::Struct(vec_struct)),
                ("bNetDirty", PropKind::Bool),
            ],
            true,
        );
        let world_info_cls = def_cls("Engine.WorldInfo", actor, vec![("TimeSeconds", PropKind::Float)], true);
        let pawn = def_cls(
            "Engine.Pawn",
            actor,
            vec![
                ("Controller", obj.clone()),
                ("BalanceDefinitionState", PropKind::Struct(bal_state_struct)),
            ],
            true,
        );
        let gbx_pawn = def_cls("GearboxFramework.GearboxPawn", pawn, vec![("SMComponent", obj.clone())], true);
        let willow_pawn = def_cls(
            "WillowGame.WillowPawn",
            gbx_pawn,
            vec![
                ("CharmedParent", obj.clone()),
                ("bGibbed", PropKind::Bool),
                ("bIsDead", PropKind::Bool),
                ("MyDeathDef", obj.clone()),
                ("StatusEffectComp", obj.clone()),
                ("ForceTechDeathIndex", PropKind::Byte { enum_: None }),
                ("BodyClass", obj.clone()),
            ],
            true,
        );
        let player_pawn = def_cls("WillowGame.WillowPlayerPawn", willow_pawn, vec![], true);
        let ai_pawn = def_cls(
            "WillowGame.WillowAIPawn",
            willow_pawn,
            vec![
                ("MyWillowMind", obj.clone()),
                ("bInjured", PropKind::Byte { enum_: None }),
                ("DamageLocationInfo", PropKind::Struct(dmg_loc_struct)),
            ],
            true,
        );
        let vehicle = def_cls("WillowGame.WillowVehicle", pawn, vec![], true);
        let base_balance = def_cls("Engine.BaseBalanceDefinition", object, vec![], true);
        let ai_balance = def_cls(
            "WillowGame.AIPawnBalanceDefinition",
            base_balance,
            vec![("Champion", PropKind::Bool)],
            true,
        );
        let _veh_balance = def_cls(
            "WillowGame.VehicleBalanceDefinition",
            base_balance,
            vec![("Champion", PropKind::Bool)],
            true,
        );
        let dt_cls = def_cls(
            "WillowGame.WillowDamageTypeDefinition",
            object,
            vec![("DamageType", PropKind::Byte { enum_: None })],
            true,
        );
        let status_def_cls = def_cls(
            "WillowGame.StatusEffectDefinition",
            object,
            vec![("StatusEffectType", PropKind::Byte { enum_: None })],
            true,
        );
        let status_comp_cls = def_cls(
            "WillowGame.StatusEffectsComponent",
            object,
            vec![(
                "ActiveStatusEffects",
                PropKind::Array(Box::new(PropKind::Struct(status_entry_struct))),
            )],
            true,
        );
        let death_def_cls = def_cls(
            "WillowGame.BodyClassDeathDefinition",
            object,
            vec![
                ("bCensorGibs", PropKind::Bool),
                (
                    "TechDeaths",
                    PropKind::Array(Box::new(PropKind::Struct(tech_death_struct))),
                ),
            ],
            true,
        );
        let body_cls = def_cls(
            "WillowGame.BodyClassDefinition",
            object,
            vec![
                ("bInjuredUseParent", PropKind::Bool),
                ("AnimationParentBody", obj.clone()),
                ("bCanBeInjured", PropKind::Bool),
                ("InjuredHealthPct", PropKind::Float),
                ("bShowDamageLocations", PropKind::Bool),
                ("DamageLocationTime", PropKind::Float),
                ("bUseDamageLocationParent", PropKind::Bool),
            ],
            true,
        );
        let ai_def_cls = def_cls(
            "GearboxFramework.AIDefinition",
            object,
            vec![("NodeList", PropKind::Array(Box::new(PropKind::Struct(ai_tree_data_struct))))],
            true,
        );
        let gbx_mind = def_cls(
            "GearboxFramework.GearboxMind",
            actor,
            vec![
                ("MyRuleEngine", obj.clone()),
                ("AIComponent", obj.clone()),
            ],
            true,
        );
        let willow_mind = def_cls(
            "WillowGame.WillowMind",
            gbx_mind,
            vec![("SpawnParent", obj.clone())],
            true,
        );
        let ai_comp = def_cls(
            "GearboxFramework.AIComponent",
            object,
            vec![
                ("AI", PropKind::Interface { class: iai_iface }),
                ("bInitialized", PropKind::Bool),
                ("AIDef", obj.clone()),
                ("CurrentTarget", obj.clone()),
                ("CurrentState", PropKind::Struct(current_state_struct)),
                ("Targets", objs.clone()),
                ("ResourceData", objs.clone()),
            ],
            true,
        );
        let willow_ai_comp = def_cls(
            "WillowGame.WillowAIComponent",
            ai_comp,
            vec![
                ("TargetLeader", PropKind::Interface { class: object }),
                ("FormationLeader", PropKind::Interface { class: object }),
                ("MyDen", obj.clone()),
                ("MyBlackboard", obj.clone()),
            ],
            true,
        );

        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );

        // Declare native functions on their owning classes; register base class methods in class method tables
        // (unwrapped, never discarding errors) so inherited lookup (`find_method`) and load-free lookup
        // (`find_loaded_method`) resolve them cleanly, while subclass overrides remain directly callable by path.
        let mut declare = |path: &str,
                           owner: ClassId,
                           params: Vec<(&str, PropKind)>,
                           ret: Option<PropKind>,
                           register_method: bool| {
            let pdecls = params
                .into_iter()
                .map(|(n, k)| PropertyDecl::new(vm.space.names.intern(n), k))
                .collect();
            let mut d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
                .with_owner(owner)
                .with_params(pdecls);
            if let Some(rk) = ret {
                d = d.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), rk));
            }
            let f = vm.declare_function(d).unwrap();
            if register_method {
                let short = path.rsplit('.').next().unwrap();
                vm.declare_method(owner, short, None, f).unwrap();
            }
            f
        };

        declare(IS_CHARMED, willow_pawn, vec![], Some(PropKind::Bool), true);
        declare(PAWN_IS_CHAMPION, pawn, vec![], Some(PropKind::Bool), true);
        declare(AI_PAWN_IS_CHAMPION, ai_pawn, vec![], Some(PropKind::Bool), false);
        declare(VEHICLE_IS_CHAMPION, vehicle, vec![], Some(PropKind::Bool), false);
        declare(
            GET_TECH_DEATH_INDEX,
            willow_pawn,
            vec![("DamageType", obj.clone())],
            Some(PropKind::Int),
            true,
        );
        declare(
            PLAY_TECH_DEATH,
            willow_pawn,
            vec![("DamageType", obj.clone())],
            Some(PropKind::Bool),
            true,
        );
        declare(
            GEARBOX_ACTIVATE_EVENT_RULE,
            gbx_mind,
            vec![("EventName", PropKind::Name)],
            Some(PropKind::Bool),
            true,
        );
        declare(
            WILLOW_ACTIVATE_EVENT_RULE,
            willow_mind,
            vec![("EventName", PropKind::Name)],
            Some(PropKind::Bool),
            false,
        );
        declare(CHECK_INJURED, ai_pawn, vec![], None, true);
        declare(ADD_HIT_LOCATION, ai_pawn, vec![("HitLocation", PropKind::Struct(vec_struct))], None, true);
        declare(
            PLAY_HARD_FLINCH,
            ai_pawn,
            vec![
                ("HitLocation", PropKind::Struct(vec_struct)),
                ("HitRegion", obj.clone()),
                ("InstigatedBy", obj.clone()),
            ],
            None,
            true,
        );
        declare(AI_SET_TARGET, ai_comp, vec![("NewTarget", obj.clone())], None, true);
        declare(AI_CLEAR_STATE, ai_comp, vec![], None, true);
        declare(WILLOW_AI_CLEAR_STATE, willow_ai_comp, vec![], None, false);

        // Bind GetHealth / GetMaxHealth on WillowPawn for CheckInjured tests.
        let health = Rc::new(Cell::new(100.0f32));
        let max_health = Rc::new(Cell::new(100.0f32));
        let hf = declare(
            "WillowGame.WillowPawn.GetHealth",
            willow_pawn,
            vec![],
            Some(PropKind::Float),
            true,
        );
        let mhf = declare(
            "WillowGame.WillowPawn.GetMaxHealth",
            willow_pawn,
            vec![],
            Some(PropKind::Float),
            true,
        );
        let h_ref = Rc::clone(&health);
        vm.register_native_for(hf, Rc::new(move |_| Ok(Value::Float(h_ref.get()))))
            .unwrap();
        let mh_ref = Rc::clone(&max_health);
        vm.register_native_for(mhf, Rc::new(move |_| Ok(Value::Float(mh_ref.get()))))
            .unwrap();

        crate::go_down::register(&mut vm).unwrap();

        Toy {
            vm,
            object,
            pawn,
            gbx_pawn,
            willow_pawn,
            player_pawn,
            ai_pawn,
            vehicle,
            ai_balance,
            dt_cls,
            status_def_cls,
            status_comp_cls,
            death_def_cls,
            body_cls,
            gbx_mind,
            willow_mind,
            willow_ai_comp,
            ai_def_cls,
            world_info_cls,
            vec_struct,
            ai_tree_data_struct,
            bal_state_struct,
            status_entry_struct,
            tech_death_struct,
            current_state_struct,
            health,
            max_health,
        }
    }

    fn make(&mut self, class: ClassId, name: &str) -> ObjRef {
        self.vm.instantiate(class, name).unwrap()
    }

    fn set(&mut self, obj: ObjRef, name: &str, value: Value) {
        let cls = self.vm.space.heap.get(obj).unwrap().class;
        let prop = self.vm.space.prop(cls, name).unwrap();
        self.vm.space.write(obj, PropAddr::scalar(prop), value).unwrap();
    }

    fn get(&self, obj: ObjRef, name: &str) -> Value {
        let cls = self.vm.space.heap.get(obj).unwrap().class;
        let prop = self.vm.space.prop(cls, name).unwrap();
        self.vm.space.read(obj, PropAddr::scalar(prop)).unwrap().clone()
    }

    fn call(&mut self, path: &str, receiver: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path).unwrap();
        self.vm.call(f, Some(receiver), args).map(|r| r.ret)
    }

    fn call_method(&mut self, receiver: ObjRef, name: &str, args: Vec<Value>) -> Result<Value, VmError> {
        let (class, state) = {
            let e = self.vm.space.heap.get(receiver).unwrap();
            (e.class, e.state)
        };
        let f = self
            .vm
            .find_method(class, name, state)
            .unwrap()
            .unwrap_or_else(|| panic!("no method {name} on class {class:?}"));
        self.vm.call(f, Some(receiver), args).map(|r| r.ret)
    }

    fn make_struct(&self, st: StructId, fields: &[(&str, Value)]) -> Value {
        let layout = self.vm.space.classes.struct_layout(st).unwrap();
        let mut sv = match layout.zero() {
            Value::Struct(s) => StructValue::clone(s),
            _ => panic!("expected struct zero"),
        };
        for (name, val) in fields {
            let id = self.vm.space.names.find(name).unwrap();
            let (entry, _) = layout.field(id).unwrap();
            sv.fields[usize::try_from(entry).unwrap()] = val.clone();
        }
        Value::Struct(Rc::new(sv))
    }
}

#[test]
fn is_charmed_reads_charmed_parent_across_pawn_classes() {
    let mut t = Toy::new(ParityMode::Off);
    let parent = t.make(t.player_pawn, "Maya");
    for (cls, name) in [
        (t.willow_pawn, "WP"),
        (t.player_pawn, "WPP"),
        (t.ai_pawn, "WAIP"),
    ] {
        let p = t.make(cls, name);
        let before = t.vm.space.heap.committed_writes();
        // Exercise inherited method lookup on subclasses (`WillowPlayerPawn`, `WillowAIPawn`).
        assert_eq!(t.call_method(p, "IsCharmed", vec![]).unwrap(), Value::Bool(false));
        assert_eq!(t.vm.space.heap.committed_writes(), before, "pure read");

        t.set(p, "CharmedParent", Value::Object(Some(parent)));
        assert_eq!(t.call_method(p, "IsCharmed", vec![]).unwrap(), Value::Bool(true));
    }
}

#[test]
fn is_champion_delegates_to_targetable_rule_for_ai_pawns_and_vehicles() {
    let mut t = Toy::new(ParityMode::Off);
    for (cls, name) in [
        (t.pawn, "P"),
        (t.gbx_pawn, "GP"),
        (t.willow_pawn, "WP"),
        (t.player_pawn, "WPP"),
    ] {
        let o = t.make(cls, name);
        // Exercise inherited method lookup across `Pawn` -> `GearboxPawn` -> `WillowPawn` -> `WillowPlayerPawn`.
        assert_eq!(t.call_method(o, "IsChampion", vec![]).unwrap(), Value::Bool(false));
    }

    let ai = t.make(t.ai_pawn, "Bullymong");
    // Exercise both inherited lookup AND the explicit WillowAIPawn.IsChampion subclass binding.
    assert_eq!(t.call_method(ai, "IsChampion", vec![]).unwrap(), Value::Bool(false));
    assert_eq!(t.call(AI_PAWN_IS_CHAMPION, ai, vec![]).unwrap(), Value::Bool(false));

    let bal = t.make(t.ai_balance, "BalDef");
    let st = t.make_struct(t.bal_state_struct, &[("BalanceDefinition", Value::Object(Some(bal)))]);
    t.set(ai, "BalanceDefinitionState", st);
    assert_eq!(t.call(AI_PAWN_IS_CHAMPION, ai, vec![]).unwrap(), Value::Bool(false));

    t.set(bal, "Champion", Value::Bool(true));
    assert_eq!(t.call_method(ai, "IsChampion", vec![]).unwrap(), Value::Bool(true));
    assert_eq!(t.call(AI_PAWN_IS_CHAMPION, ai, vec![]).unwrap(), Value::Bool(true));

    // WillowVehicle shares the same balance-delegating IsChampion rule (VehicleBalanceDefinition.Champion).
    let veh = t.make(t.vehicle, "Runner");
    assert_eq!(t.call_method(veh, "IsChampion", vec![]).unwrap(), Value::Bool(false));
    assert_eq!(t.call(VEHICLE_IS_CHAMPION, veh, vec![]).unwrap(), Value::Bool(false));

    let veh_bal_cls = t.vm.space.classes.by_path("WillowGame.VehicleBalanceDefinition").unwrap();
    let veh_bal = t.make(veh_bal_cls, "VehBalDef");
    let vst = t.make_struct(t.bal_state_struct, &[("BalanceDefinition", Value::Object(Some(veh_bal)))]);
    t.set(veh, "BalanceDefinitionState", vst);
    assert_eq!(t.call(VEHICLE_IS_CHAMPION, veh, vec![]).unwrap(), Value::Bool(false));

    t.set(veh_bal, "Champion", Value::Bool(true));
    assert_eq!(t.call_method(veh, "IsChampion", vec![]).unwrap(), Value::Bool(true));
    assert_eq!(t.call(VEHICLE_IS_CHAMPION, veh, vec![]).unwrap(), Value::Bool(true));
}

/// `#841` section 3: verifies the exact swapped Shock/Corrosive mapping (`1->1, 2->3, 4->2, 7->4`).
#[test]
fn get_tech_death_index_implements_swapped_shock_and_corrosive_mapping() {
    let mut t = Toy::new(ParityMode::Off);
    let pawn = t.make(t.ai_pawn, "Bullymong");
    let comp = t.make(t.status_comp_cls, "StatusComp");
    let death = t.make(t.death_def_cls, "DeathDef");
    t.set(pawn, "StatusEffectComp", Value::Object(Some(comp)));
    t.set(pawn, "MyDeathDef", Value::Object(Some(death)));

    let dt_fire = t.make(t.dt_cls, "DT_Fire");
    t.set(dt_fire, "DamageType", Value::Byte(1));
    let dt_shock = t.make(t.dt_cls, "DT_Shock");
    t.set(dt_shock, "DamageType", Value::Byte(2));
    let dt_corr = t.make(t.dt_cls, "DT_Corrosive");
    t.set(dt_corr, "DamageType", Value::Byte(4));
    let dt_amp = t.make(t.dt_cls, "DT_Amp");
    t.set(dt_amp, "DamageType", Value::Byte(7));
    let dt_normal = t.make(t.dt_cls, "DT_Normal");
    t.set(dt_normal, "DamageType", Value::Byte(0));

    // TechDeaths[0]=Fire, [1]=Shock, [2]=Corrosive, [3]=Amp.
    let td0 = t.make_struct(
        t.tech_death_struct,
        &[("DamageTypeTriggers", Value::Array(Rc::new(vec![Value::Object(Some(dt_fire))])))],
    );
    let td1 = t.make_struct(
        t.tech_death_struct,
        &[("DamageTypeTriggers", Value::Array(Rc::new(vec![Value::Object(Some(dt_shock))])))],
    );
    let td2 = t.make_struct(
        t.tech_death_struct,
        &[("DamageTypeTriggers", Value::Array(Rc::new(vec![Value::Object(Some(dt_corr))])))],
    );
    let td3 = t.make_struct(
        t.tech_death_struct,
        &[("DamageTypeTriggers", Value::Array(Rc::new(vec![Value::Object(Some(dt_amp))])))],
    );
    t.set(death, "TechDeaths", Value::Array(Rc::new(vec![td0, td1, td2, td3])));

    let status_def = t.make(t.status_def_cls, "StatusDef");
    let status_entry = t.make_struct(
        t.status_entry_struct,
        &[("StatusEffectDefinition", Value::Object(Some(status_def)))],
    );
    t.set(comp, "ActiveStatusEffects", Value::Array(Rc::new(vec![status_entry])));

    // Shock (DamageType=2) MUST match STATUS_EFFECT_Shock (3) and NOT STATUS_EFFECT_Corrosive (2).
    t.set(status_def, "StatusEffectType", Value::Byte(2)); // Corrosive active
    assert_eq!(
        t.call(GET_TECH_DEATH_INDEX, pawn, vec![Value::Object(Some(dt_shock))]).unwrap(),
        Value::Int(-1),
        "Shock damage must NOT match Corrosive status (2)"
    );
    assert_eq!(
        t.call(GET_TECH_DEATH_INDEX, pawn, vec![Value::Object(Some(dt_corr))]).unwrap(),
        Value::Int(2),
        "Corrosive damage (4) MUST match Corrosive status (2)"
    );

    t.set(status_def, "StatusEffectType", Value::Byte(3)); // Shock active
    assert_eq!(
        t.call(GET_TECH_DEATH_INDEX, pawn, vec![Value::Object(Some(dt_shock))]).unwrap(),
        Value::Int(1),
        "Shock damage (2) MUST match Shock status (3)"
    );
    assert_eq!(
        t.call(GET_TECH_DEATH_INDEX, pawn, vec![Value::Object(Some(dt_corr))]).unwrap(),
        Value::Int(-1),
        "Corrosive damage must NOT match Shock status (3)"
    );

    // Incendiary (1) -> Ignite (1) -> index 0; Amp (7) -> Amp (4) -> index 3; Normal (0) -> -1.
    t.set(status_def, "StatusEffectType", Value::Byte(1));
    assert_eq!(
        t.call(GET_TECH_DEATH_INDEX, pawn, vec![Value::Object(Some(dt_fire))]).unwrap(),
        Value::Int(0)
    );
    t.set(status_def, "StatusEffectType", Value::Byte(4));
    assert_eq!(
        t.call(GET_TECH_DEATH_INDEX, pawn, vec![Value::Object(Some(dt_amp))]).unwrap(),
        Value::Int(3)
    );
    assert_eq!(
        t.call(GET_TECH_DEATH_INDEX, pawn, vec![Value::Object(Some(dt_normal))]).unwrap(),
        Value::Int(-1)
    );
}

#[test]
fn play_tech_death_returns_false_on_normal_kills_and_refuses_active_tech_death() {
    let mut t = Toy::new(ParityMode::Off);
    let pawn = t.make(t.ai_pawn, "Bullymong");
    let dt_normal = t.make(t.dt_cls, "DT_Normal");
    t.set(dt_normal, "DamageType", Value::Byte(0));

    // MyDeathDef == None -> false, zero writes.
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(
        t.call(PLAY_TECH_DEATH, pawn, vec![Value::Object(Some(dt_normal))]).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // bGibbed == true -> false, zero writes.
    let death = t.make(t.death_def_cls, "DeathDef");
    let comp = t.make(t.status_comp_cls, "StatusComp");
    t.set(pawn, "MyDeathDef", Value::Object(Some(death)));
    t.set(pawn, "StatusEffectComp", Value::Object(Some(comp)));
    t.set(pawn, "bGibbed", Value::Bool(true));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(
        t.call(PLAY_TECH_DEATH, pawn, vec![Value::Object(Some(dt_normal))]).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Normal kill with non-255 out-of-range ForceTechDeathIndex (5 >= TechDeaths.len()==1) ->
    // MUST commit a write storing 255 (-1 wrapped to u8) and return false cleanly.
    t.set(pawn, "bGibbed", Value::Bool(false));
    t.set(pawn, "ForceTechDeathIndex", Value::Byte(5));
    let dt_fire = t.make(t.dt_cls, "DT_Fire");
    t.set(dt_fire, "DamageType", Value::Byte(1));
    let td0 = t.make_struct(
        t.tech_death_struct,
        &[("DamageTypeTriggers", Value::Array(Rc::new(vec![Value::Object(Some(dt_fire))])))],
    );
    t.set(death, "TechDeaths", Value::Array(Rc::new(vec![td0])));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(
        t.call_method(pawn, "PlayTechDeath", vec![Value::Object(Some(dt_normal))]).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(t.get(pawn, "ForceTechDeathIndex"), Value::Byte(255));
    assert_eq!(
        t.vm.space.heap.committed_writes(),
        before + 1,
        "normal-kill path must commit the ForceTechDeathIndex=255 write"
    );

    // Active elemental tech death (matching Ignite status + Fire trigger): writes ForceTechDeathIndex=0 and
    // refuses NotRead carrying `after_partial_writes`.
    let status_def = t.make(t.status_def_cls, "StatusIgnite");
    t.set(status_def, "StatusEffectType", Value::Byte(1));
    let status_entry = t.make_struct(
        t.status_entry_struct,
        &[("StatusEffectDefinition", Value::Object(Some(status_def)))],
    );
    t.set(comp, "ActiveStatusEffects", Value::Array(Rc::new(vec![status_entry])));
    match t.call(PLAY_TECH_DEATH, pawn, vec![Value::Object(Some(dt_fire))]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("expected NotRead after partial write, got {other:?}"),
    }
    assert_eq!(t.get(pawn, "ForceTechDeathIndex"), Value::Byte(0));
}

#[test]
fn activate_event_rule_returns_false_when_empty_and_refuses_populated_paths() {
    let mut t = Toy::new(ParityMode::Off);
    let mind = t.make(t.willow_mind, "Mind_0");
    let comp = t.make(t.willow_ai_comp, "AIComp_0");
    let died = Value::Name(t.vm.space.names.intern("Died"));

    // No rule engine, no AIComponent -> false.
    assert_eq!(
        t.call(WILLOW_ACTIVATE_EVENT_RULE, mind, vec![died.clone()]).unwrap(),
        Value::Bool(false)
    );

    // AIComponent with AIDef == None -> false.
    t.set(mind, "AIComponent", Value::Object(Some(comp)));
    assert_eq!(
        t.call(WILLOW_ACTIVATE_EVENT_RULE, mind, vec![died.clone()]).unwrap(),
        Value::Bool(false)
    );

    // AIComponent with bound IAIInterface object and non-None AIDef -> NotRead (via both inherited and explicit
    // WillowMind.ActivateEventRule bindings).
    let ai_def = t.make(t.object, "AIDef_0");
    let iai_cls = t.vm.space.classes.by_path("GearboxFramework.IAIInterface").unwrap();
    let iai_obj = t.make(iai_cls, "BoundAI_0");
    t.set(comp, "AI", Value::Interface(Some(iai_obj)));
    t.set(comp, "AIDef", Value::Object(Some(ai_def)));
    match t.call_method(mind, "ActivateEventRule", vec![died.clone()]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead via inherited lookup for populated AIComponent, got {other:?}"),
    }
    match t.call(WILLOW_ACTIVATE_EVENT_RULE, mind, vec![died.clone()]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead via explicit WillowMind binding for populated AIComponent, got {other:?}"),
    }

    // MyRuleEngine != None -> NotRead even on bare GearboxMind.
    let gmind = t.make(t.gbx_mind, "GMind_0");
    let engine = t.make(t.object, "RuleEngine_0");
    t.set(gmind, "MyRuleEngine", Value::Object(Some(engine)));
    match t.call(GEARBOX_ACTIVATE_EVENT_RULE, gmind, vec![died]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead for MyRuleEngine != None, got {other:?}"),
    }
}

#[test]
fn check_injured_exits_immediately_when_dead_and_gates_live_transitions() {
    let mut t = Toy::new(ParityMode::Off);
    let pawn = t.make(t.ai_pawn, "Bullymong");
    let mind = t.make(t.willow_mind, "Mind");
    let parent_body = t.make(t.body_cls, "ParentBody");
    let child_body = t.make(t.body_cls, "ChildBody");
    t.set(parent_body, "bCanBeInjured", Value::Bool(true));
    t.set(parent_body, "InjuredHealthPct", Value::Float(0.25));
    t.set(child_body, "bInjuredUseParent", Value::Bool(true));
    t.set(child_body, "AnimationParentBody", Value::Object(Some(parent_body)));
    t.set(pawn, "BodyClass", Value::Object(Some(child_body)));
    t.set(pawn, "MyWillowMind", Value::Object(Some(mind)));

    // 1. Dead pawn (`bIsDead == true`) returns immediately with zero writes even with Health == 0 and bCanBeInjured.
    t.health.set(0.0);
    t.set(pawn, "bIsDead", Value::Bool(true));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call(CHECK_INJURED, pawn, vec![]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 2. Live pawn above InjuredHealthPct with bInjured == 0 -> no-op.
    t.set(pawn, "bIsDead", Value::Bool(false));
    t.health.set(50.0);
    t.max_health.set(100.0);
    assert_eq!(t.call(CHECK_INJURED, pawn, vec![]).unwrap(), Value::None);

    // 3. Live pawn below InjuredHealthPct (10 / 100 < 0.25) with bCanBeInjured == true -> refuses NotRead.
    t.health.set(10.0);
    match t.call(CHECK_INJURED, pawn, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead on live injured transition, got {other:?}"),
    }

    // 4. Live pawn with bCanBeInjured == false -> no-op even at low health.
    t.set(parent_body, "bCanBeInjured", Value::Bool(false));
    assert_eq!(t.call(CHECK_INJURED, pawn, vec![]).unwrap(), Value::None);
}

#[test]
fn ai_set_target_and_clear_state_noop_when_idle_and_refuse_active_changes() {
    let mut t = Toy::new(ParityMode::Off);
    let comp = t.make(t.willow_ai_comp, "AIComp");
    let target = t.make(t.player_pawn, "Maya");

    // SetTarget(None) when CurrentTarget == None -> exact no-op.
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call(AI_SET_TARGET, comp, vec![Value::Object(None)]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // SetTarget(Some(target)) when CurrentTarget == None -> NotRead, zero writes.
    match t.call(AI_SET_TARGET, comp, vec![Value::Object(Some(target))]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead on SetTarget change, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // ClearState on idle WillowAIComponent with non-null CurrentTarget and non-empty Targets:
    // ClearState never reads or modifies CurrentTarget or Targets (NATIVE_AI_CLEAR_STATE.md §1.2).
    let mind = t.make(t.willow_mind, "Mind_0");
    let other_mind = t.make(t.willow_mind, "OtherMind");
    t.set(comp, "AI", Value::Interface(Some(mind)));
    t.set(comp, "CurrentTarget", Value::Object(Some(target)));
    t.set(comp, "Targets", Value::Array(Rc::new(vec![Value::Object(Some(target))])));
    t.set(comp, "TargetLeader", Value::Interface(Some(other_mind)));
    t.set(comp, "FormationLeader", Value::Interface(None));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(comp, "ClearState", vec![]).unwrap(), Value::None);
    assert_eq!(t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert_eq!(t.get(comp, "CurrentTarget"), Value::Object(Some(target)));
    assert_eq!(t.get(comp, "Targets"), Value::Array(Rc::new(vec![Value::Object(Some(target))])));
    assert_eq!(t.get(comp, "TargetLeader"), Value::Interface(Some(other_mind)));

    // ClearState with TargetLeader == comp (NOT this.AI) leaves TargetLeader untouched;
    // TargetLeader == this.AI clears TargetLeader = None (shutdown-state gate passes on live script calls).
    t.set(comp, "TargetLeader", Value::Interface(Some(comp)));
    assert_eq!(t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "TargetLeader"), Value::Interface(Some(comp)), "compared against this.AI, not this");

    t.set(comp, "TargetLeader", Value::Interface(Some(mind)));
    assert_eq!(t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "TargetLeader"), Value::Interface(None), "TargetLeader == this.AI cleared");

    // FormationLeader == this.AI and TargetLeader == other_mind reproduces the native SetTargetLeader quirk:
    // clears TargetLeader = None while leaving FormationLeader unchanged.
    t.set(comp, "TargetLeader", Value::Interface(Some(other_mind)));
    t.set(comp, "FormationLeader", Value::Interface(Some(mind)));
    assert_eq!(t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "TargetLeader"), Value::Interface(None), "SetTargetLeader(None, false) quirk");
    assert_eq!(t.get(comp, "FormationLeader"), Value::Interface(Some(mind)), "FormationLeader unchanged");

    // Dead FormationLeader (bDeleteMe == true) is pruned to None.
    t.set(other_mind, "bDeleteMe", Value::Bool(true));
    t.set(comp, "FormationLeader", Value::Interface(Some(other_mind)));
    assert_eq!(t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "FormationLeader"), Value::Interface(None), "dead FormationLeader pruned");

    // Active CurrentState with bound AI and non-null AIDef refuses NotPorted with zero writes.
    let aidef = t.make(t.ai_def_cls, "AIDef_Active");
    t.set(comp, "AIDef", Value::Object(Some(aidef)));
    let state_obj = t.make(t.object, "ActionObj");
    let cs = t.make_struct(t.current_state_struct, &[("State", Value::Object(Some(state_obj)))]);
    t.set(comp, "CurrentState", cs);
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(comp, "ClearState", vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), CLEAR_STATE_ACTIVE_NOT_PORTED);
        }
        other => panic!("expected NotPorted on ClearState with active CurrentState, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
}

#[test]
fn clear_state_covers_aidef_reset_shared_template_unloaded_and_resources() {
    let mut t = Toy::new(ParityMode::Off);
    let comp = t.make(t.willow_ai_comp, "AIComp_2");
    let mind = t.make(t.willow_mind, "Mind_2");
    let action = t.make(t.object, "Action_0");
    let res = t.make(t.object, "Resource_0");
    t.set(comp, "AI", Value::Interface(Some(mind)));

    // 1. Shared cooked template AIDef (Origin::Export) with default NodeList:
    // clears AIComponent.AIDef = None WITHOUT touching NodeList.
    let shared_aidef = t
        .vm
        .space
        .alloc(t.ai_def_cls, "SharedAIDef", None, Origin::Export { package: 0, index: 1 })
        .unwrap();
    let default_node = t.make_struct(
        t.ai_tree_data_struct,
        &[
            ("AI", Value::Interface(None)),
            ("Resource", Value::Object(None)),
            ("NextTimedRun", Value::Float(0.0)),
            ("NextTimedFail", Value::Float(0.0)),
            ("Action", Value::Object(None)),
        ],
    );
    t.set(shared_aidef, "NodeList", Value::Array(Rc::new(vec![default_node.clone()])));
    t.set(comp, "AIDef", Value::Object(Some(shared_aidef)));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "AIDef"), Value::Object(None), "AIDef cleared");
    assert_eq!(t.vm.space.heap.committed_writes(), before + 1, "only AIDef = None written");
    assert_eq!(
        t.get(shared_aidef, "NodeList"),
        Value::Array(Rc::new(vec![default_node.clone()])),
        "shared template NodeList untouched"
    );

    // 2. Resident AIDef with non-null Action in NodeList -> explicitly refuses NotPorted (TheAIFactory action pool
    // return) with zero writes, regardless of ownership.
    let action_node = t.make_struct(
        t.ai_tree_data_struct,
        &[
            ("AI", Value::Interface(None)),
            ("Resource", Value::Object(None)),
            ("NextTimedRun", Value::Float(0.0)),
            ("NextTimedFail", Value::Float(0.0)),
            ("Action", Value::Object(Some(action))),
        ],
    );
    let private_action_aidef = t
        .vm
        .space
        .alloc(t.ai_def_cls, "PrivateActionAIDef", Some(comp), Origin::Runtime)
        .unwrap();
    t.set(private_action_aidef, "NodeList", Value::Array(Rc::new(vec![action_node])));
    t.set(comp, "AIDef", Value::Object(Some(private_action_aidef)));
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), CLEAR_STATE_ACTION_NOT_PORTED);
        }
        other => panic!("expected NotPorted for non-null Action, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "zero writes on Action refusal");

    // 3. Shared (Origin::Export) or unverified-ownership (Origin::Runtime, outer=None) resident AIDef with non-default
    // AI/timers -> explicitly refuses NotPorted with zero writes.
    let dirty_node = t.make_struct(
        t.ai_tree_data_struct,
        &[
            ("AI", Value::Interface(Some(mind))),
            ("Resource", Value::Object(Some(res))),
            ("NextTimedRun", Value::Float(3.5)),
            ("NextTimedFail", Value::Float(1.25)),
            ("Action", Value::Object(None)),
        ],
    );
    t.set(shared_aidef, "NodeList", Value::Array(Rc::new(vec![dirty_node.clone()])));
    t.set(comp, "AIDef", Value::Object(Some(shared_aidef)));
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), CLEAR_STATE_OWNERSHIP_NOT_PORTED);
        }
        other => panic!("expected NotPorted for dirty shared AIDef, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "zero writes on shared AIDef refusal");

    let unverified_rt_aidef = t.make(t.ai_def_cls, "UnverifiedRuntimeAIDef");
    t.set(unverified_rt_aidef, "NodeList", Value::Array(Rc::new(vec![dirty_node.clone()])));
    t.set(comp, "AIDef", Value::Object(Some(unverified_rt_aidef)));
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), CLEAR_STATE_OWNERSHIP_NOT_PORTED);
        }
        other => panic!("expected NotPorted for unverified-ownership runtime AIDef, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "zero writes on unverified-ownership refusal");

    // 4. Proven-private runtime AIDef (Origin::Runtime, outer == Some(comp)) with non-default AI/timers and
    // Action == None: refuses NotPorted when ResourceData is non-empty, otherwise resets AI/timers (preserving
    // Resource) and clears AIDef = None.
    let private_aidef = t
        .vm
        .space
        .alloc(t.ai_def_cls, "PrivateRuntimeAIDef", Some(comp), Origin::Runtime)
        .unwrap();
    t.set(private_aidef, "NodeList", Value::Array(Rc::new(vec![dirty_node])));
    t.set(comp, "AIDef", Value::Object(Some(private_aidef)));
    t.set(comp, "ResourceData", Value::Array(Rc::new(vec![Value::Object(Some(res))])));
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), CLEAR_STATE_RESOURCE_NOT_PORTED);
        }
        other => panic!("expected NotPorted on active ResourceData, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    t.set(comp, "ResourceData", Value::Array(Rc::new(vec![])));
    assert_eq!(t.call(AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "AIDef"), Value::Object(None));
    let expected_node = t.make_struct(
        t.ai_tree_data_struct,
        &[
            ("AI", Value::Interface(None)),
            ("Resource", Value::Object(Some(res))),
            ("NextTimedRun", Value::Float(0.0)),
            ("NextTimedFail", Value::Float(0.0)),
            ("Action", Value::Object(None)),
        ],
    );
    assert_eq!(t.get(private_aidef, "NodeList"), Value::Array(Rc::new(vec![expected_node])));

    // 5. Unloaded AIDef handle: refuses NotRead with zero writes when bInitialized == true, ResourceData is
    // non-empty, parent AI exists, or CurrentState is non-null with unbound AI; clears AIDef without loading
    // when bInitialized == false, CurrentState == None, ResourceData is empty, and no parent AI exists.
    let unloaded_aidef = t
        .vm
        .space
        .alloc_stand_in(t.ai_def_cls, "UnloadedAIDef", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    t.set(comp, "AIDef", Value::Object(Some(unloaded_aidef)));
    t.set(comp, "bInitialized", Value::Bool(true));
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead on initialized unloaded AIDef, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Non-empty ResourceData with unloaded AIDef -> NotRead, zero writes.
    t.set(comp, "bInitialized", Value::Bool(false));
    t.set(comp, "ResourceData", Value::Array(Rc::new(vec![Value::Object(Some(res))])));
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_UNLOADED_AIDEF_RESOURCE_DATA);
        }
        other => panic!("expected NotRead on unloaded AIDef + ResourceData, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    t.set(comp, "ResourceData", Value::Array(Rc::new(vec![])));

    // Parent AI present (`MyDen != None`) with unloaded AIDef -> NotRead, zero writes.
    let den = t.make(t.object, "PopDen_0");
    t.set(comp, "MyDen", Value::Object(Some(den)));
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead on unloaded AIDef + parent AI, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    t.set(comp, "MyDen", Value::Object(None));

    // Unbound AI with non-null CurrentState and unloaded AIDef -> Step 1 passes, Step 2 refuses NotRead zero writes.
    t.set(comp, "AI", Value::Interface(None));
    let state_obj = t.make(t.object, "UnboundStateObj");
    let cs = t.make_struct(t.current_state_struct, &[("State", Value::Object(Some(state_obj)))]);
    t.set(comp, "CurrentState", cs);
    let before = t.vm.space.heap.committed_writes();
    match t.call(AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_UNLOADED_AIDEF_CURRENT_STATE);
        }
        other => panic!("expected NotRead on unloaded AIDef + non-null CurrentState + unbound AI, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Clean unloaded AIDef (CurrentState == None, bInitialized == false, empty ResourceData, no parent AI) -> clears.
    let zero_cs = t.make_struct(t.current_state_struct, &[("State", Value::Object(None))]);
    t.set(comp, "CurrentState", zero_cs);
    t.set(comp, "AI", Value::Interface(Some(mind)));
    assert_eq!(t.call(AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "AIDef"), Value::Object(None));
}

/// Standalone Step 3 leader-read preflight atomicity regression (`NATIVE_AI_CLEAR_STATE.md` §3):
/// When Steps 1 & 2 pass — including a proven-private resident `AIDef` with non-default `NodeList` fields that
/// Step 2 would otherwise reset and clear — ANY Step 3 leader-read / liveness / parent-traversal preflight failure
/// MUST refuse with `NotRead` and ZERO writes across `AIDef`, `AI`, `AIDef.NodeList`, `TargetLeader`, `FormationLeader`.
#[test]
fn clear_state_step3_leader_preflight_failure_leaves_zero_writes() {
    // Subcase A: unloaded FormationLeader whose actor liveness cannot be resolved without loading.
    let mut t = Toy::new(ParityMode::Off);
    let comp = t.make(t.willow_ai_comp, "AIComp_Step3");
    let mind = t.make(t.willow_mind, "Mind_Step3");
    let unloaded_fl = t
        .vm
        .space
        .alloc_stand_in(t.willow_mind, "UnloadedFormationLeader", Origin::Resource { package: 0, index: 7 })
        .unwrap();
    let private_aidef = t
        .vm
        .space
        .alloc(t.ai_def_cls, "PrivateAIDef_Step3", Some(comp), Origin::Runtime)
        .unwrap();
    let dirty_node = t.make_struct(
        t.ai_tree_data_struct,
        &[
            ("AI", Value::Interface(Some(mind))),
            ("Resource", Value::Object(None)),
            ("NextTimedRun", Value::Float(4.25)),
            ("NextTimedFail", Value::Float(2.5)),
            ("Action", Value::Object(None)),
        ],
    );
    let dirty_nodes = Value::Array(Rc::new(vec![dirty_node]));
    t.set(private_aidef, "NodeList", dirty_nodes.clone());
    t.set(comp, "AI", Value::Interface(Some(mind)));
    t.set(comp, "AIDef", Value::Object(Some(private_aidef)));
    t.set(comp, "TargetLeader", Value::Interface(Some(mind)));
    t.set(comp, "FormationLeader", Value::Interface(Some(unloaded_fl)));

    let before = t.vm.space.heap.committed_writes();
    match t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead on unloaded FormationLeader, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "zero writes on unloaded FormationLeader");
    assert_eq!(t.get(comp, "AIDef"), Value::Object(Some(private_aidef)));
    assert_eq!(t.get(comp, "AI"), Value::Interface(Some(mind)));
    assert_eq!(t.get(private_aidef, "NodeList"), dirty_nodes);
    assert_eq!(t.get(comp, "TargetLeader"), Value::Interface(Some(mind)));
    assert_eq!(t.get(comp, "FormationLeader"), Value::Interface(Some(unloaded_fl)));

    // Subcase B: unwired parent WillowAIComponent traversal (`MyDen != None`) with live leaders.
    t.set(comp, "FormationLeader", Value::Interface(Some(mind)));
    let den = t.make(t.object, "PopDen_Step3");
    t.set(comp, "MyDen", Value::Object(Some(den)));
    let before = t.vm.space.heap.committed_writes();
    match t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_PARENT_NOT_READ);
        }
        other => panic!("expected NotRead on unwired parent WillowAIComponent traversal, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "zero writes on unwired parent traversal");
    assert_eq!(t.get(comp, "AIDef"), Value::Object(Some(private_aidef)));
    assert_eq!(t.get(comp, "AI"), Value::Interface(Some(mind)));
    assert_eq!(t.get(private_aidef, "NodeList"), dirty_nodes);
    assert_eq!(t.get(comp, "TargetLeader"), Value::Interface(Some(mind)));
    assert_eq!(t.get(comp, "FormationLeader"), Value::Interface(Some(mind)));

    // Subcase B2: residency-only-on-dereference — unloaded non-AIComponent outer and unloaded AI without SpawnParent
    // (`gbx_mind`) are never dereferenced, so ClearState succeeds cleanly and clears TargetLeader == AI; an unloaded
    // AI whose class declares `SpawnParent` (`willow_mind` in Toy) IS dereferenced and refuses write-free with NotRead.
    let cold_outer = t.vm.space.alloc_stand_in(t.object, "ColdOuter", Origin::Resource { package: 0, index: 1 }).unwrap();
    let cold_gbx_ai = t.vm.space.alloc_stand_in(t.gbx_mind, "ColdGbxMind", Origin::Resource { package: 0, index: 2 }).unwrap();
    let comp_cold = t.vm.space.alloc(t.willow_ai_comp, "CompCold", Some(cold_outer), Origin::Runtime).unwrap();
    t.set(comp_cold, "AI", Value::Interface(Some(cold_gbx_ai)));
    t.set(comp_cold, "TargetLeader", Value::Interface(Some(cold_gbx_ai)));
    t.set(comp_cold, "FormationLeader", Value::Interface(None));
    t.call(WILLOW_AI_CLEAR_STATE, comp_cold, vec![]).unwrap();
    assert_eq!(t.get(comp_cold, "TargetLeader"), Value::Interface(None));
    let cold_sp_ai = t.vm.space.alloc_stand_in(t.willow_mind, "ColdSpawnParentMind", Origin::Resource { package: 0, index: 3 }).unwrap();
    t.set(comp_cold, "AI", Value::Interface(Some(cold_sp_ai)));
    t.set(comp_cold, "TargetLeader", Value::Interface(Some(cold_sp_ai)));
    let w_before_sp = t.vm.space.heap.committed_writes();
    match t.call(WILLOW_AI_CLEAR_STATE, comp_cold, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead on unloaded AI declaring SpawnParent, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), w_before_sp);

    // Subcase C: unreadable/missing root TargetLeader/FormationLeader property on a WillowAIComponent layout.
    let mut space = ObjectSpace::new();
    let obj = space.classes.define("Core.Object", None, vec![]).unwrap();
    let ok = PropKind::Object { class: obj };
    let decl = |names: &mut ow_object::names::NameTable, name: &str, kind: PropKind| {
        PropertyDecl::new(names.intern(name), kind)
    };
    let iai = space.classes.define("GearboxFramework.IAIInterface", Some(obj), vec![]).unwrap();
    let tree_st = space
        .classes
        .define_struct(
            "GearboxFramework.AIComponent.AITreeData",
            None,
            vec![
                decl(&mut space.names, "AI", PropKind::Interface { class: iai }),
                decl(&mut space.names, "NextTimedRun", PropKind::Float),
                decl(&mut space.names, "NextTimedFail", PropKind::Float),
                decl(&mut space.names, "Action", ok.clone()),
            ],
        )
        .unwrap();
    let ai_def_c = space
        .classes
        .define(
            "GearboxFramework.AIDefinition",
            Some(obj),
            vec![decl(&mut space.names, "NodeList", PropKind::Array(Box::new(PropKind::Struct(tree_st))))],
        )
        .unwrap();
    let ai_c = space
        .classes
        .define(
            "GearboxFramework.AIComponent",
            Some(obj),
            vec![
                decl(&mut space.names, "AI", PropKind::Interface { class: iai }),
                decl(&mut space.names, "AIDef", ok.clone()),
            ],
        )
        .unwrap();
    // WillowAIComponent intentionally missing `TargetLeader` and `FormationLeader` properties.
    let willow_ai_c = space.classes.define("WillowGame.WillowAIComponent", Some(ai_c), vec![]).unwrap();
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(WILLOW_AI_CLEAR_STATE).unwrap(), WILLOW_AI_CLEAR_STATE)
                .with_owner(willow_ai_c),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let c_comp = vm.instantiate(willow_ai_c, "ShortLeaderComp").unwrap();
    let c_mind = vm.instantiate(obj, "ShortLeaderMind").unwrap();
    let c_aidef = vm.space.alloc(ai_def_c, "PrivateAIDef_Short", Some(c_comp), Origin::Runtime).unwrap();
    let mut s_val = vm.space.classes.struct_layout(tree_st).unwrap().zero().clone();
    if let Value::Struct(ref mut rc) = s_val {
        let sv = Rc::make_mut(rc);
        sv.fields[0] = Value::Interface(Some(c_mind));
        sv.fields[1] = Value::Float(7.0);
        sv.fields[2] = Value::Float(1.0);
    }
    let nodes_val = Value::Array(Rc::new(vec![s_val]));
    let p_nl = vm.space.prop(ai_def_c, "NodeList").unwrap();
    let p_ai = vm.space.prop(willow_ai_c, "AI").unwrap();
    let p_ad = vm.space.prop(willow_ai_c, "AIDef").unwrap();
    vm.space.write(c_aidef, PropAddr::scalar(p_nl), nodes_val.clone()).unwrap();
    vm.space.write(c_comp, PropAddr::scalar(p_ai), Value::Interface(Some(c_mind))).unwrap();
    vm.space.write(c_comp, PropAddr::scalar(p_ad), Value::Object(Some(c_aidef))).unwrap();

    let before = vm.space.heap.committed_writes();
    match vm.call(f_clear, Some(c_comp), vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead on missing root leader property, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before, "zero writes on missing root leader property");
    assert_eq!(vm.space.read(c_comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(Some(c_aidef)));
    assert_eq!(vm.space.read(c_comp, PropAddr::scalar(p_ai)).unwrap(), &Value::Interface(Some(c_mind)));
    assert_eq!(vm.space.read(c_aidef, PropAddr::scalar(p_nl)).unwrap(), &nodes_val);
}

/// Review r1 (#847) Finding 2: `ActivateEventRule` verifies `IAIInterface` implementation read-only before refusing
/// with `NotRead` (an object that does NOT implement `IAIInterface` returns `false`, even with non-None `AIDef`).
#[test]
fn activate_event_rule_verifies_iai_interface_before_refusing() {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-iai-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "InterfaceProperty"]);
        let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
        let iai = real_class(&mut t, "IAIInterface", object, object, INTERFACE_FLAGS, &[]);
        let mind = real_class(&mut t, "GearboxMind", object, object, 2, &[iai]);
        t.prop("Object", mind, "MyRuleEngine", 0, object);
        t.prop("Object", mind, "AIComponent", 0, object);
        let _non_ai = real_class(&mut t, "NonAIObject", object, object, 2, &[]);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let obj = t.p.add_import("Core", "Class", pkg, "Object");
        let gbx_mind = t.p.add_import("Core", "Class", pkg, "GearboxMind");
        let _wmind = real_class(&mut t, "WillowMind", gbx_mind, obj, 2, &[]);
        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let object = vm.find_class("GearboxFramework.Object").unwrap();
    let iai = vm.find_class("GearboxFramework.IAIInterface").unwrap();
    let willow_mind = vm.find_class("WillowGame.WillowMind").unwrap();
    let non_ai_cls = vm.find_class("GearboxFramework.NonAIObject").unwrap();
    vm.resolve_interface_tables(willow_mind);
    vm.resolve_interface_tables(non_ai_cls);

    // Define GearboxFramework.AIComponent holding AI (interface) and AIDef (object).
    let obj = PropKind::Object { class: object };
    let ai_comp_props = vec![
        PropertyDecl::new(vm.space.names.intern("AI"), PropKind::Interface { class: iai }),
        PropertyDecl::new(vm.space.names.intern("AIDef"), obj),
    ];
    let ai_comp_cls = vm
        .space
        .classes
        .define("GearboxFramework.AIComponent", Some(object), ai_comp_props)
        .unwrap();

    let d = FunctionDecl::native(
        ObjectPath::parse(WILLOW_ACTIVATE_EVENT_RULE).unwrap(),
        WILLOW_ACTIVATE_EVENT_RULE,
    )
    .with_owner(willow_mind)
    .with_params(vec![PropertyDecl::new(vm.space.names.intern("EventName"), PropKind::Name)])
    .with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Bool));
    let f_act = vm.declare_function(d).unwrap();
    crate::go_down::register(&mut vm).unwrap();

    let mind = vm.instantiate(willow_mind, "Mind").unwrap();
    let comp = vm.instantiate(ai_comp_cls, "AIComp").unwrap();
    let ai_def = vm.instantiate(object, "AIDef").unwrap();
    let non_ai = vm.instantiate(non_ai_cls, "NotAnAI").unwrap();
    let set_prop = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    set_prop(&mut vm, mind, "AIComponent", Value::Object(Some(comp)));
    set_prop(&mut vm, comp, "AIDef", Value::Object(Some(ai_def)));

    // 1. Non-IAIInterface object in AI with non-None AIDef -> returns false cleanly, zero loads/writes!
    set_prop(&mut vm, comp, "AI", Value::Interface(Some(non_ai)));
    let died = Value::Name(vm.space.names.intern("Died"));
    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    assert_eq!(vm.call(f_act, Some(mind), vec![died.clone()]).unwrap().ret, Value::Bool(false));
    assert_eq!(vm.space.heap.committed_writes(), before_writes);
    assert_eq!(vm.defs.load_transitions(), before_loads);

    // 2. GearboxMind / WillowMind (implements IAIInterface) in AI with non-None AIDef -> NotRead, zero loads/writes!
    set_prop(&mut vm, comp, "AI", Value::Interface(Some(mind)));
    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    match vm.call(f_act, Some(mind), vec![died]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead for bound IAIInterface + AIDef, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before_writes);
    assert_eq!(vm.defs.load_transitions(), before_loads);

    // 3. Review r2 (#847) Finding 1: cold/declared-only `GearboxFramework.IAIInterface` (undefined layout) must
    // return `NotRead` with ZERO loads and ZERO writes (never treat missing reflection key as a negative cast).
    let dir2 = std::env::temp_dir().join(format!(
        "ow-combat-l3-iai-cold-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir2);
    let defs2 = DefStore::from_synthetic(
        &dir2,
        &[
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm2 = Vm::new(
        ObjectSpace::new(),
        defs2,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let object2 = vm2.find_class("GearboxFramework.Object").unwrap();
    // Only declare IAIInterface (cold / undefined layout -> is_defined() is false).
    let cold_iai = vm2.space.classes.declare("GearboxFramework.IAIInterface").unwrap();
    assert!(!vm2.space.classes.get_layout(cold_iai).unwrap().is_defined());
    let wmind2 = vm2.find_class("WillowGame.WillowMind").unwrap();
    let ai_comp2_cls = vm2
        .space
        .classes
        .define(
            "GearboxFramework.AIComponent",
            Some(object2),
            vec![
                PropertyDecl::new(vm2.space.names.intern("AI"), PropKind::Interface { class: cold_iai }),
                PropertyDecl::new(vm2.space.names.intern("AIDef"), PropKind::Object { class: object2 }),
            ],
        )
        .unwrap();
    let d_act2 = FunctionDecl::native(
        ObjectPath::parse(WILLOW_ACTIVATE_EVENT_RULE).unwrap(),
        WILLOW_ACTIVATE_EVENT_RULE,
    )
    .with_owner(wmind2)
    .with_params(vec![PropertyDecl::new(vm2.space.names.intern("EventName"), PropKind::Name)])
    .with_result(PropertyDecl::new(vm2.space.names.intern("ReturnValue"), PropKind::Bool));
    let f_act2 = vm2.declare_function(d_act2).unwrap();
    crate::go_down::register(&mut vm2).unwrap();
    let mind2 = vm2.instantiate(wmind2, "Mind2").unwrap();
    let comp2 = vm2.instantiate(ai_comp2_cls, "AIComp2").unwrap();
    let ai_def2 = vm2.instantiate(object2, "AIDef2").unwrap();
    set_prop(&mut vm2, mind2, "AIComponent", Value::Object(Some(comp2)));
    set_prop(&mut vm2, comp2, "AI", Value::Interface(Some(mind2)));
    set_prop(&mut vm2, comp2, "AIDef", Value::Object(Some(ai_def2)));
    let died2 = Value::Name(vm2.space.names.intern("Died"));
    let before_writes = vm2.space.heap.committed_writes();
    let before_loads = vm2.defs.load_transitions();
    let before_code_loads = vm2.class_code_loads();
    match vm2.call(f_act2, Some(mind2), vec![died2]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead for cold IAIInterface layout, got {other:?}"),
    }
    assert_eq!(vm2.space.heap.committed_writes(), before_writes);
    assert_eq!(vm2.defs.load_transitions(), before_loads);
    assert_eq!(vm2.class_code_loads(), before_code_loads);

    let _ = std::fs::remove_dir_all(&dir2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Review r1 (#847) Finding 3: live `CheckInjured` resolves `GetHealth` / `GetMaxHealth` through load-free lookup
/// and returns `NotRead` with ZERO class-code loads when the pawn class's code is not loaded yet.
#[test]
fn check_injured_refuses_unloaded_health_getters_without_loading() {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-check-injured-load-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::new(&["Float"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let wp = t.class("WillowPawn", obj);
        t.function(
            wp,
            "GetHealth",
            &[],
            Some(("Float", 0)),
            &[],
            &FunctionSpec::new(NATIVE_FN_FLAGS, "GetHealth"),
            |_| None,
        );
        t.function(
            wp,
            "GetMaxHealth",
            &[],
            Some(("Float", 0)),
            &[],
            &FunctionSpec::new(NATIVE_FN_FLAGS, "GetMaxHealth"),
            |_| None,
        );
        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", core.as_slice()), ("WillowGame.upk", willow.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let object = vm.find_class("Core.Object").unwrap();
    // Define WillowPawn's layout directly through CodeIndex WITHOUT loading its class code!
    let base_wp = {
        let (code, store) = vm.defs.code_mut();
        let key = code.find_class(store, "WillowGame.WillowPawn").unwrap();
        code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key)
            .unwrap()
    };
    assert_eq!(vm.find_loaded_method(base_wp, "GetHealth", None), None, "code not loaded yet");
    let obj = PropKind::Object { class: object };
    let body_cls = vm
        .space
        .classes
        .define(
            "WillowGame.BodyClassDefinition",
            Some(object),
            vec![
                PropertyDecl::new(vm.space.names.intern("bInjuredUseParent"), PropKind::Bool),
                PropertyDecl::new(vm.space.names.intern("AnimationParentBody"), obj.clone()),
                PropertyDecl::new(vm.space.names.intern("bCanBeInjured"), PropKind::Bool),
                PropertyDecl::new(vm.space.names.intern("InjuredHealthPct"), PropKind::Float),
            ],
        )
        .unwrap();
    let ai_pawn = vm
        .space
        .classes
        .define(
            "WillowGame.WillowAIPawn",
            Some(base_wp),
            vec![
                PropertyDecl::new(vm.space.names.intern("bDeleteMe"), PropKind::Bool),
                PropertyDecl::new(vm.space.names.intern("bIsDead"), PropKind::Bool),
                PropertyDecl::new(vm.space.names.intern("BodyClass"), obj.clone()),
                PropertyDecl::new(vm.space.names.intern("MyWillowMind"), obj),
                PropertyDecl::new(vm.space.names.intern("bInjured"), PropKind::Byte { enum_: None }),
            ],
        )
        .unwrap();
    let f_check = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(CHECK_INJURED).unwrap(), CHECK_INJURED).with_owner(ai_pawn),
        )
        .unwrap();
    // Bind only CheckInjured (not WillowPawn natives, which would load WillowPawn's class code).
    vm.register_native_for(f_check, Rc::new(check_injured)).unwrap();

    let pawn = vm.instantiate(ai_pawn, "LiveAI").unwrap();
    let mind = vm.instantiate(object, "Mind").unwrap();
    let body = vm.instantiate(body_cls, "Body").unwrap();
    let set_prop = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    set_prop(&mut vm, body, "bCanBeInjured", Value::Bool(true));
    set_prop(&mut vm, body, "InjuredHealthPct", Value::Float(0.25));
    set_prop(&mut vm, pawn, "BodyClass", Value::Object(Some(body)));
    set_prop(&mut vm, pawn, "MyWillowMind", Value::Object(Some(mind)));

    // WillowPawn's package code has NOT been loaded -> CheckInjured must return NotRead with ZERO class-code loads
    // and ZERO writes!
    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    let before_code_loads = vm.class_code_loads();
    match vm.call(f_check, Some(pawn), vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead when GetHealth/GetMaxHealth code is unloaded, got {other:?}"),
    }
    assert_eq!(vm.class_code_loads(), before_code_loads, "must not load class code");
    assert_eq!(vm.defs.load_transitions(), before_loads, "must not load defs");
    assert_eq!(vm.space.heap.committed_writes(), before_writes, "must not write");

    // Review r2 (#847) Finding 2: callable GetHealth (spy) + unavailable GetMaxHealth -> CheckInjured must resolve
    // BOTH getters before invoking either, so GetHealth is called 0 times with 0 class-code loads and 0 writes.
    let mut vm_half = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let h_obj = vm_half.space.classes.define("Core.Object", None, vec![]).unwrap();
    let h_okind = PropKind::Object { class: h_obj };
    let h_body_cls = vm_half
        .space
        .classes
        .define(
            "WillowGame.BodyClassDefinition",
            Some(h_obj),
            vec![
                PropertyDecl::new(vm_half.space.names.intern("bInjuredUseParent"), PropKind::Bool),
                PropertyDecl::new(vm_half.space.names.intern("AnimationParentBody"), h_okind.clone()),
                PropertyDecl::new(vm_half.space.names.intern("bCanBeInjured"), PropKind::Bool),
                PropertyDecl::new(vm_half.space.names.intern("InjuredHealthPct"), PropKind::Float),
            ],
        )
        .unwrap();
    let h_ai_cls = vm_half
        .space
        .classes
        .define(
            "WillowGame.WillowAIPawn",
            Some(h_obj),
            vec![
                PropertyDecl::new(vm_half.space.names.intern("bDeleteMe"), PropKind::Bool),
                PropertyDecl::new(vm_half.space.names.intern("bIsDead"), PropKind::Bool),
                PropertyDecl::new(vm_half.space.names.intern("BodyClass"), h_okind.clone()),
                PropertyDecl::new(vm_half.space.names.intern("MyWillowMind"), h_okind),
                PropertyDecl::new(vm_half.space.names.intern("bInjured"), PropKind::Byte { enum_: None }),
            ],
        )
        .unwrap();
    let f_check_h = vm_half
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(CHECK_INJURED).unwrap(), CHECK_INJURED).with_owner(h_ai_cls),
        )
        .unwrap();
    vm_half.register_native_for(f_check_h, Rc::new(check_injured)).unwrap();
    // Register ONLY GetHealth (with a call counter spy); GetMaxHealth is unavailable.
    let d_get_health = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowAIPawn.GetHealth").unwrap(),
        "WillowGame.WillowAIPawn.GetHealth",
    )
    .with_owner(h_ai_cls)
    .with_result(PropertyDecl::new(vm_half.space.names.intern("ReturnValue"), PropKind::Float));
    let f_get_health = vm_half.declare_function(d_get_health).unwrap();
    vm_half.declare_method(h_ai_cls, "GetHealth", None, f_get_health).unwrap();
    let get_health_calls = Rc::new(Cell::new(0u32));
    let spy = Rc::clone(&get_health_calls);
    vm_half
        .register_native_for(
            f_get_health,
            Rc::new(move |_| {
                spy.set(spy.get() + 1);
                Ok(Value::Float(50.0))
            }),
        )
        .unwrap();

    let h_pawn = vm_half.instantiate(h_ai_cls, "HalfPawn").unwrap();
    let h_mind = vm_half.instantiate(h_obj, "HalfMind").unwrap();
    let h_body = vm_half.instantiate(h_body_cls, "HalfBody").unwrap();
    set_prop(&mut vm_half, h_body, "bCanBeInjured", Value::Bool(true));
    set_prop(&mut vm_half, h_body, "InjuredHealthPct", Value::Float(0.25));
    set_prop(&mut vm_half, h_pawn, "BodyClass", Value::Object(Some(h_body)));
    set_prop(&mut vm_half, h_pawn, "MyWillowMind", Value::Object(Some(h_mind)));

    let before_writes = vm_half.space.heap.committed_writes();
    let before_code_loads = vm_half.class_code_loads();
    match vm_half.call(f_check_h, Some(h_pawn), vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead when GetMaxHealth is unavailable, got {other:?}"),
    }
    assert_eq!(get_health_calls.get(), 0, "GetHealth must NOT run before GetMaxHealth is resolved");
    assert_eq!(vm_half.class_code_loads(), before_code_loads);
    assert_eq!(vm_half.space.heap.committed_writes(), before_writes);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Review r1 (#847) Finding 4: fixed-array (`array_dim != 1`) fields are rejected as `VmError::Script` in both
/// tech-death nested structs and the champion helper (`targetable.rs`).
#[test]
fn fixed_array_declarations_rejected_in_tech_death_and_champion_helpers() {
    let mut t = Toy::new(ParityMode::Off);
    let obj = PropKind::Object { class: t.object };
    let objs = PropKind::Array(Box::new(obj.clone()));

    // 1. Tech-death: fixed-array StatusEffectDefinition[2] -> VmError::Script, zero writes.
    let bad_se_struct = t
        .vm
        .space
        .classes
        .define_struct(
            "Test.BadStatusEffectData",
            None,
            vec![
                PropertyDecl::new(t.vm.space.names.intern("StatusEffectDefinition"), obj.clone())
                    .with_array_dim(2),
            ],
        )
        .unwrap();
    let bad_comp_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.BadStatusComp",
            Some(t.object),
            vec![PropertyDecl::new(
                t.vm.space.names.intern("ActiveStatusEffects"),
                PropKind::Array(Box::new(PropKind::Struct(bad_se_struct))),
            )],
        )
        .unwrap();
    let pawn = t.make(t.ai_pawn, "BadPawn");
    let dt_fire = t.make(t.dt_cls, "DT_Fire");
    t.set(dt_fire, "DamageType", Value::Byte(1));
    let death = t.make(t.death_def_cls, "DeathDef");
    let bad_comp = t.make(bad_comp_cls, "BadComp");
    let se_zero = t.vm.space.classes.struct_layout(bad_se_struct).unwrap().zero().clone();
    t.set(bad_comp, "ActiveStatusEffects", Value::Array(Rc::new(vec![se_zero])));
    t.set(pawn, "StatusEffectComp", Value::Object(Some(bad_comp)));
    t.set(pawn, "MyDeathDef", Value::Object(Some(death)));
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(
        t.call_method(pawn, "GetTechDeathIndexForDamageType", vec![Value::Object(Some(dt_fire))]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 2. Tech-death: fixed-array DamageTypeTriggers[2] -> VmError::Script, zero writes.
    let good_comp = t.make(t.status_comp_cls, "GoodComp");
    let status_def = t.make(t.status_def_cls, "StatusIgnite");
    t.set(status_def, "StatusEffectType", Value::Byte(1));
    let status_entry = t.make_struct(
        t.status_entry_struct,
        &[("StatusEffectDefinition", Value::Object(Some(status_def)))],
    );
    t.set(good_comp, "ActiveStatusEffects", Value::Array(Rc::new(vec![status_entry])));
    t.set(pawn, "StatusEffectComp", Value::Object(Some(good_comp)));

    let bad_td_struct = t
        .vm
        .space
        .classes
        .define_struct(
            "Test.BadTechDeathData",
            None,
            vec![PropertyDecl::new(t.vm.space.names.intern("DamageTypeTriggers"), objs).with_array_dim(2)],
        )
        .unwrap();
    let bad_death_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.BadDeathDef",
            Some(t.object),
            vec![PropertyDecl::new(
                t.vm.space.names.intern("TechDeaths"),
                PropKind::Array(Box::new(PropKind::Struct(bad_td_struct))),
            )],
        )
        .unwrap();
    let bad_death = t.make(bad_death_cls, "BadDeath");
    let td_zero = t.vm.space.classes.struct_layout(bad_td_struct).unwrap().zero().clone();
    t.set(bad_death, "TechDeaths", Value::Array(Rc::new(vec![td_zero])));
    t.set(pawn, "MyDeathDef", Value::Object(Some(bad_death)));
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(
        t.call_method(pawn, "GetTechDeathIndexForDamageType", vec![Value::Object(Some(dt_fire))]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 3. Champion helper: fixed-array BalanceDefinition[2] inside BalanceDefinitionState -> VmError::Script.
    let bad_bal_state = t
        .vm
        .space
        .classes
        .define_struct(
            "Test.BadBalState",
            None,
            vec![PropertyDecl::new(t.vm.space.names.intern("BalanceDefinition"), obj.clone()).with_array_dim(2)],
        )
        .unwrap();
    let bad_ai_sub = t
        .vm
        .space
        .classes
        .define(
            "Test.BadStateAIPawn",
            Some(t.ai_pawn),
            vec![PropertyDecl::new(
                t.vm.space.names.intern("BalanceDefinitionState"),
                PropKind::Struct(bad_bal_state),
            )],
        )
        .unwrap();
    let bad_ai = t.make(bad_ai_sub, "BadAI");
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(
        t.call_method(bad_ai, "IsChampion", vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 4. Champion helper: fixed-array BalanceDefinitionState[2] on pawn -> VmError::Script.
    let bad_arr_state_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.BadArrStateAIPawn",
            Some(t.ai_pawn),
            vec![PropertyDecl::new(
                t.vm.space.names.intern("BalanceDefinitionState"),
                PropKind::Struct(t.bal_state_struct),
            )
            .with_array_dim(2)],
        )
        .unwrap();
    let bad_arr_ai = t.make(bad_arr_state_cls, "BadArrAI");
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(
        t.call_method(bad_arr_ai, "IsChampion", vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 5. Champion helper: fixed-array Champion[2] on AIPawnBalanceDefinition subclass -> VmError::Script.
    let bad_bal_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.BadChampionBal",
            Some(t.ai_balance),
            vec![PropertyDecl::new(t.vm.space.names.intern("Champion"), PropKind::Bool).with_array_dim(2)],
        )
        .unwrap();
    let bad_bal = t.make(bad_bal_cls, "BadBal");
    let ai_ok = t.make(t.ai_pawn, "GoodAI");
    let st = t.make_struct(t.bal_state_struct, &[("BalanceDefinition", Value::Object(Some(bad_bal)))]);
    t.set(ai_ok, "BalanceDefinitionState", st);
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(
        t.call_method(ai_ok, "IsChampion", vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(t.vm.space.heap.committed_writes(), before);
}

#[test]
fn non_resident_receivers_and_reference_mode_are_handled_cleanly() {
    let mut t = Toy::new(ParityMode::Off);
    let short_pawn = t
        .vm
        .space
        .alloc_stand_in(t.ai_pawn, "ShortPawn", Origin::Default { class: t.ai_pawn })
        .unwrap();
    for (path, expected) in [
        (IS_CHARMED, Missing::NotRead),
        (AI_PAWN_IS_CHAMPION, Missing::NotPorted),
        (PLAY_TECH_DEATH, Missing::NotRead),
        (CHECK_INJURED, Missing::NotRead),
        (ADD_HIT_LOCATION, Missing::NotRead),
        (PLAY_HARD_FLINCH, Missing::NotRead),
    ] {
        match t.call(path, short_pawn, vec![]) {
            Err(VmError::NotYet(n)) => assert_eq!(n.missing, expected, "{path}: {n}"),
            other => panic!("expected {expected:?} for non-resident receiver on {path}, got {other:?}"),
        }
    }

    // Reference mode leaves all L3 death-tail natives unbound.
    let r = Toy::new(ParityMode::Reference);
    for path in [
        IS_CHARMED,
        PAWN_IS_CHAMPION,
        AI_PAWN_IS_CHAMPION,
        VEHICLE_IS_CHAMPION,
        PLAY_TECH_DEATH,
        GET_TECH_DEATH_INDEX,
        GEARBOX_ACTIVATE_EVENT_RULE,
        WILLOW_ACTIVATE_EVENT_RULE,
        CHECK_INJURED,
        ADD_HIT_LOCATION,
        PLAY_HARD_FLINCH,
        AI_SET_TARGET,
        AI_CLEAR_STATE,
        WILLOW_AI_CLEAR_STATE,
    ] {
        assert!(!r.vm.has_native(path), "Reference must not bind {path}");
    }
    assert!(t.vm.native_shadows().is_empty(), "Off must produce zero native shadows");
}

#[test]
fn add_hit_location_walks_parent_body_throttles_and_writes_relative_offset() {
    let _audit = ow_vm::api::audit_new_vms(true);
    let mut t = Toy::new(ParityMode::Off);
    let vec_val = |t: &Toy, x: f32, y: f32, z: f32| {
        t.make_struct(t.vec_struct, &[("X", Value::Float(x)), ("Y", Value::Float(y)), ("Z", Value::Float(z))])
    };
    let ai = t.make(t.ai_pawn, "Skag_0");
    let world = t.make(t.world_info_cls, "WorldInfo_0");
    let hit = vec_val(&t, 15.0, 18.0, 42.0);
    t.set(ai, "Location", vec_val(&t, 10.0, 20.0, 30.0));

    // 1. BodyClass == None -> exact no-op.
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "AddHitLocation", vec![hit.clone()]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert_eq!(t.get(ai, "bNetDirty"), Value::Bool(false));

    // 2. Root BodyClass.bShowDamageLocations == false -> exact no-op.
    let root = t.make(t.body_cls, "RootBody");
    let child = t.make(t.body_cls, "ChildBody");
    t.set(child, "AnimationParentBody", Value::Object(Some(root)));
    t.set(child, "bUseDamageLocationParent", Value::Bool(false));
    t.set(ai, "BodyClass", Value::Object(Some(child)));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "AddHitLocation", vec![hit.clone()]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 3. WorldInfo == None -> exact no-op even when bShowDamageLocations == true.
    t.set(root, "bShowDamageLocations", Value::Bool(true));
    t.set(root, "DamageLocationTime", Value::Float(0.5));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "AddHitLocation", vec![hit.clone()]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 4. First hit at t = 1.0 (1.0 - 0.0 >= 0.5): writes 3 fields in native order (`#905` @ `f62e48bba`):
    // DamageLocationInfo.Location = (5, -2, 12), bNetDirty = true, DamageLocationInfo.Time = 1.0.
    t.set(ai, "WorldInfo", Value::Object(Some(world)));
    t.set(world, "TimeSeconds", Value::Float(1.0));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "AddHitLocation", vec![hit.clone()]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before + 3, "Location, bNetDirty, Time");
    assert_eq!(t.get(ai, "bNetDirty"), Value::Bool(true));
    let info = t.get(ai, "DamageLocationInfo");
    assert_eq!(struct_field(&t.vm, &info, "Time", "test").unwrap(), &Value::Float(1.0));
    assert_eq!(
        read_vector_xyz_typed(&t.vm, struct_field(&t.vm, &info, "Location", "test").unwrap(), Some(t.vec_struct), "loc", "test").unwrap(),
        (5.0, -2.0, 12.0)
    );

    // 5. Second hit at t = 1.2 (1.2 - 1.0 < 0.5): throttled no-op (zero writes, bNetDirty stays false).
    t.set(ai, "bNetDirty", Value::Bool(false));
    t.set(world, "TimeSeconds", Value::Float(1.2));
    let hit2 = vec_val(&t, 99.0, 99.0, 99.0);
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "AddHitLocation", vec![hit2]).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert_eq!(t.get(ai, "bNetDirty"), Value::Bool(false));

    // 6. Third hit at t = 1.5 (1.5 - 1.0 >= 0.5): updates Location, Time = 1.5, bNetDirty = true.
    t.set(world, "TimeSeconds", Value::Float(1.5));
    let hit3 = vec_val(&t, 20.0, 25.0, 40.0);
    assert_eq!(t.call_method(ai, "AddHitLocation", vec![hit3]).unwrap(), Value::None);
    assert_eq!(t.get(ai, "bNetDirty"), Value::Bool(true));
    let info = t.get(ai, "DamageLocationInfo");
    assert_eq!(struct_field(&t.vm, &info, "Time", "test").unwrap(), &Value::Float(1.5));
    assert_eq!(
        read_vector_xyz_typed(&t.vm, struct_field(&t.vm, &info, "Location", "test").unwrap(), Some(t.vec_struct), "loc", "test").unwrap(),
        (10.0, 5.0, 10.0)
    );

    // 7. Cyclic AnimationParentBody -> VmError::Script, write-free.
    t.set(root, "AnimationParentBody", Value::Object(Some(child)));
    let before = t.vm.space.heap.committed_writes();
    assert!(matches!(t.call_method(ai, "AddHitLocation", vec![hit.clone()]), Err(VmError::Script { .. })));
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 8. Unloaded BodyClass / AnimationParentBody / WorldInfo -> NotRead, write-free.
    let unloaded_body = t.vm.space.alloc_stand_in(t.body_cls, "UnloadedBody", Origin::Default { class: t.body_cls }).unwrap();
    t.set(root, "AnimationParentBody", Value::Object(Some(unloaded_body)));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(ai, "AddHitLocation", vec![hit.clone()]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead on unloaded parent body, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    t.set(root, "AnimationParentBody", Value::Object(None));
    let unloaded_wi = t
        .vm
        .space
        .alloc_stand_in(t.world_info_cls, "UnloadedWorld", Origin::Default { class: t.world_info_cls })
        .unwrap();
    t.set(ai, "WorldInfo", Value::Object(Some(unloaded_wi)));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(ai, "AddHitLocation", vec![hit]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead on unloaded WorldInfo, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert!(t.vm.native_shadows().is_empty(), "zero native shadows");
}

#[test]
fn play_hard_flinch_early_exits_and_refuses_live_flinch() {
    let mut t = Toy::new(ParityMode::Off);
    let ai = t.make(t.ai_pawn, "Skag_1");
    let body = t.make(t.body_cls, "Body_1");
    let sm = t.make(t.object, "SMComp_1");
    let mind = t.make(t.willow_mind, "Mind_1");
    let ai_comp = t.make(t.willow_ai_comp, "AIComp_1");
    let hit = t.make_struct(t.vec_struct, &[("X", Value::Float(0.0)), ("Y", Value::Float(0.0)), ("Z", Value::Float(0.0))]);
    let args = || vec![hit.clone(), Value::Object(None), Value::Object(None)];

    // Gate 1: BodyClass == None -> no-op.
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "PlayHardFlinch", args()).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Gate 2: SMComponent == None -> no-op.
    t.set(ai, "BodyClass", Value::Object(Some(body)));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "PlayHardFlinch", args()).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Gate 3: MyWillowMind == None -> no-op.
    t.set(ai, "SMComponent", Value::Object(Some(sm)));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "PlayHardFlinch", args()).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Gate 4: MyWillowMind.AIComponent == None -> no-op.
    t.set(ai, "MyWillowMind", Value::Object(Some(mind)));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "PlayHardFlinch", args()).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Gate 5: bIsDead == true or bDeleteMe == true -> no-op.
    t.set(mind, "AIComponent", Value::Object(Some(ai_comp)));
    t.set(ai, "bIsDead", Value::Bool(true));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "PlayHardFlinch", args()).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    t.set(ai, "bIsDead", Value::Bool(false));
    t.set(ai, "bDeleteMe", Value::Bool(true));
    let before = t.vm.space.heap.committed_writes();
    assert_eq!(t.call_method(ai, "PlayHardFlinch", args()).unwrap(), Value::None);
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Live pawn with all five present -> typed NotRead, write-free.
    t.set(ai, "bDeleteMe", Value::Bool(false));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(ai, "PlayHardFlinch", args()) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert_eq!(n.what.as_ref(), PLAY_HARD_FLINCH_NOT_READ);
        }
        other => panic!("expected NotRead on live PlayHardFlinch, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // Unloaded MyWillowMind -> typed NotRead (not resident), write-free.
    let unloaded_mind = t
        .vm
        .space
        .alloc_stand_in(t.willow_mind, "UnloadedMind", Origin::Default { class: t.willow_mind })
        .unwrap();
    t.set(ai, "MyWillowMind", Value::Object(Some(unloaded_mind)));
    match t.call_method(ai, "PlayHardFlinch", args()) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("MyWillowMind"), "{n}");
        }
        other => panic!("expected NotRead on unloaded MyWillowMind, got {other:?}"),
    }
}

#[test]
fn clear_state_and_add_hit_location_reject_truncated_and_mismatched_structs_write_free() {
    let mut t = Toy::new(ParityMode::Off);
    let comp = t.make(t.willow_ai_comp, "AIComp_Trunc");
    let aidef = t.make(t.ai_def_cls, "AIDef_Trunc");
    t.vm.space.heap.get_mut(aidef).unwrap().outer = Some(comp);
    t.set(comp, "AIDef", Value::Object(Some(aidef)));

    // 1. Truncated AITreeData struct in AIDef.NodeList must return VmError::Script (never silently swallow and clear AIDef).
    let p_nodes = t.vm.space.prop(t.ai_def_cls, "NodeList").unwrap();
    let slot_nodes = t.vm.space.classes.resolve(t.ai_def_cls, PropAddr::scalar(p_nodes)).unwrap();
    t.vm.space.heap.get_mut(aidef).unwrap().slots[slot_nodes] =
        Value::array(vec![Value::structure(t.ai_tree_data_struct, vec![])]);
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(comp, "ClearState", vec![]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("missing slot"), "{message}"),
        other => panic!("expected VmError::Script for truncated AITreeData, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "truncated AITreeData must be write-free");
    assert_eq!(t.get(comp, "AIDef"), Value::Object(Some(aidef)), "AIDef must stay untouched");

    // 2. Mismatched struct type in AIDef.NodeList -> VmError::Script write-free.
    t.vm.space.heap.get_mut(aidef).unwrap().slots[slot_nodes] = Value::array(vec![Value::structure(
        t.vec_struct,
        vec![Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)],
    )]);
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(comp, "ClearState", vec![]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("unexpected struct type"), "{message}"),
        other => panic!("expected VmError::Script for mismatched NodeList entry, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert_eq!(t.get(comp, "AIDef"), Value::Object(Some(aidef)));

    // 3. Mismatched struct type in AddHitLocation's DamageLocationInfo -> VmError::Script write-free.
    let ai = t.make(t.ai_pawn, "Skag_BadInfo");
    let body = t.make(t.body_cls, "Body_BadInfo");
    let wi = t.make(t.world_info_cls, "WI_BadInfo");
    t.set(body, "bShowDamageLocations", Value::Bool(true));
    t.set(body, "DamageLocationTime", Value::Float(0.0));
    t.set(wi, "TimeSeconds", Value::Float(5.0));
    t.set(ai, "BodyClass", Value::Object(Some(body)));
    t.set(ai, "WorldInfo", Value::Object(Some(wi)));
    let p_info = t.vm.space.prop(t.ai_pawn, "DamageLocationInfo").unwrap();
    let slot_info = t.vm.space.classes.resolve(t.ai_pawn, PropAddr::scalar(p_info)).unwrap();
    t.vm.space.heap.get_mut(ai).unwrap().slots[slot_info] =
        Value::structure(t.vec_struct, vec![Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)]);
    let hit = t.make_struct(t.vec_struct, &[("X", Value::Float(1.0)), ("Y", Value::Float(2.0)), ("Z", Value::Float(3.0))]);
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(ai, "AddHitLocation", vec![hit]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("unexpected struct type"), "{message}"),
        other => panic!("expected VmError::Script for mismatched DamageLocationInfo, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
}

#[test]
fn read_required_leader_propagates_slot_missing_and_stale() {
    use ow_object::heap::HeapError;

    let mut t = Toy::new(ParityMode::Off);
    let comp = t.make(t.willow_ai_comp, "AIComp_TruncLeader");
    let p_tgt = t.vm.space.prop(t.willow_ai_comp, "TargetLeader").unwrap();
    let slot_tgt = t.vm.space.classes.resolve(t.willow_ai_comp, PropAddr::scalar(p_tgt)).unwrap();
    t.vm.space.heap.get_mut(comp).unwrap().slots.truncate(slot_tgt);

    let err = read_required_leader(&t.vm, comp, "TargetLeader", "AIComponent.ClearState").unwrap_err();
    assert!(
        matches!(err, VmError::Heap(HeapError::SlotMissing { .. })),
        "expected HeapError::SlotMissing, got {err:?}"
    );

    t.vm.space.heap.free(comp).unwrap();
    let err_stale = read_required_leader(&t.vm, comp, "TargetLeader", "AIComponent.ClearState").unwrap_err();
    assert!(
        matches!(err_stale, VmError::Heap(HeapError::Stale(_))),
        "expected HeapError::Stale, got {err_stale:?}"
    );
}

/// Sol r1 P2 (`l3_death_tail.rs:739`): `ClearState` must follow the bound AI's (`AIComponent.AI`) `Owner` chain
/// (cycle-guarded & bounded, checking residency load-free) so a den member with `MyDen == None` is not mistaken for
/// the root component.
#[test]
fn clear_state_follows_owner_chain_to_den_even_when_my_den_is_none() {
    let mut t = Toy::new(ParityMode::Off);
    let obj_k = PropKind::Object { class: t.object };
    let decl = |names: &mut ow_object::names::NameTable, name: &str, kind: PropKind| {
        PropertyDecl::new(names.intern(name), kind)
    };
    let actor_cls = t
        .vm
        .space
        .classes
        .define("Test.OwnedActor", Some(t.object), vec![decl(&mut t.vm.space.names, "Owner", obj_k.clone())])
        .unwrap();
    let den_cls = t
        .vm
        .space
        .classes
        .define("WillowGame.WillowAIDen", Some(actor_cls), vec![])
        .unwrap();
    let mind_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.OwnedMind",
            Some(actor_cls),
            vec![decl(&mut t.vm.space.names, "AIComponent", obj_k)],
        )
        .unwrap();

    let comp = t.make(t.willow_ai_comp, "AIComp_DenMember");
    let aidef = t.make(t.ai_def_cls, "AIDef_DenMember");
    t.vm.space.heap.get_mut(aidef).unwrap().outer = Some(comp);
    t.set(comp, "AIDef", Value::Object(Some(aidef)));
    // MyDen is explicitly None on comp!
    assert_eq!(t.get(comp, "MyDen"), Value::Object(None));

    let mind = t.make(mind_cls, "Mind_DenMember");
    let middle = t.make(actor_cls, "MiddlePawn");
    let den = t.make(den_cls, "Den_Root");
    t.set(mind, "AIComponent", Value::Object(Some(comp)));
    t.set(comp, "AI", Value::Interface(Some(mind)));

    // 1. Direct Owner -> Den (`mind.Owner == den`) while `comp.MyDen == None`: refuses write-free!
    t.set(mind, "Owner", Value::Object(Some(den)));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(comp, "ClearState", vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_PARENT_NOT_READ);
        }
        other => panic!("expected NotRead for den member via mind.Owner -> Den, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "zero writes when Owner leads to Den");
    assert_eq!(t.get(comp, "AIDef"), Value::Object(Some(aidef)));

    // 2. Multi-hop Owner chain (`mind.Owner == middle`, `middle.Owner == den`): refuses write-free!
    t.set(mind, "Owner", Value::Object(Some(middle)));
    t.set(middle, "Owner", Value::Object(Some(den)));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(comp, "ClearState", vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_PARENT_NOT_READ);
        }
        other => panic!("expected NotRead for multi-hop Owner -> Den, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 3. Unloaded Owner ancestor -> typed NotRead, zero writes!
    let unloaded_owner = t
        .vm
        .space
        .alloc_stand_in(actor_cls, "UnloadedOwner", Origin::Default { class: actor_cls })
        .unwrap();
    t.set(mind, "Owner", Value::Object(Some(unloaded_owner)));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(comp, "ClearState", vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{n}"),
        other => panic!("expected NotRead for unloaded Owner ancestor, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);

    // 4. Lone mind (`mind.Owner == None`, `mind.AIComponent == Some(comp)`) succeeds as root!
    t.set(mind, "Owner", Value::Object(None));
    t.call_method(comp, "ClearState", vec![]).unwrap();
    assert_eq!(t.get(comp, "AIDef"), Value::Object(None));
}

/// Sol r1 P2 (`l3_death_tail.rs:871`): when `DefStore` skipped decoding `AIDef.NodeList`, `ClearState` must refuse
/// with typed `NotRead` and zero writes rather than trusting the empty class default in the slot.
#[test]
fn clear_state_refuses_skipped_aidef_node_list_with_zero_writes() {
    use ow_package::testkit::ints;

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-skipped-nodelist-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ObjectProperty", "ArrayProperty", "StructProperty"]);
        let obj = t.class("Object", 0);
        let tree_st = {
            let mut e = ow_package::testkit::Export::new(t.import("ScriptStruct"), "AITreeData", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", tree_st, "Resource", 0, obj);
        let ai_def = t.class("AIDefinition", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_def, "NodeList", "Struct", tree_st);
        let ai_comp = t.class("AIComponent", obj);
        t.prop("Object", ai_comp, "AIDef", 0, ai_def);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let ai_def_imp = t.p.add_import("Core", "Class", pkg, "AIDefinition");
        // Tag NodeList with a truncated/invalid ArrayProperty payload so DefStore skips it and leaves empty default.
        let mut body = ints(&[0]);
        body.extend(t.p.tag("NodeList", "ArrayProperty", &[0x01]));
        body.extend_from_slice(&t.none);
        t.p.add_export(ai_def_imp, "AIDef_Skipped", body);
        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gbx.as_slice()), ("GD_SkippedAI.upk", data.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let ai_comp_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let ai_def_cls = vm.find_class("GearboxFramework.AIDefinition").unwrap();
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(AI_CLEAR_STATE).unwrap(), AI_CLEAR_STATE).with_owner(ai_comp_cls),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let aidef = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_SkippedAI.AIDef_Skipped").unwrap())
        .unwrap()
        .unwrap();
    let p_nodes = vm.space.prop(ai_def_cls, "NodeList").unwrap();
    assert!(vm.defs.is_skipped(&vm.space, aidef, p_nodes), "fixture must mark AIDef.NodeList as skipped");

    let comp = vm.instantiate(ai_comp_cls, "Comp_Skipped").unwrap();
    let p_ad = vm.space.prop(ai_comp_cls, "AIDef").unwrap();
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(aidef))).unwrap();

    let before = vm.space.heap.committed_writes();
    match vm.call(f_clear, Some(comp), vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(n.what.contains("skipped"), "{n}");
        }
        other => panic!("expected NotRead on skipped AIDef.NodeList, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before, "zero writes when AIDef.NodeList was skipped");
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(Some(aidef)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 P3 (`l3_death_tail.rs:1230`): `AddHitLocation` must reject an unrelated 3-float struct whose `StructId`
/// does not match the reflected `HitLocation` `Vector` parameter type.
#[test]
fn add_hit_location_rejects_unrelated_three_float_struct() {
    let mut t = Toy::new(ParityMode::Off);
    let decl = |names: &mut ow_object::names::NameTable, name: &str| PropertyDecl::new(names.intern(name), PropKind::Float);
    let fake_vec = t
        .vm
        .space
        .classes
        .define_struct(
            "Test.FakeVec3",
            None,
            vec![
                decl(&mut t.vm.space.names, "X"),
                decl(&mut t.vm.space.names, "Y"),
                decl(&mut t.vm.space.names, "Z"),
            ],
        )
        .unwrap();
    let ai = t.make(t.ai_pawn, "Skag_FakeVec");
    let body = t.make(t.body_cls, "Body_FakeVec");
    let wi = t.make(t.world_info_cls, "WI_FakeVec");
    t.set(body, "bShowDamageLocations", Value::Bool(true));
    t.set(body, "DamageLocationTime", Value::Float(0.0));
    t.set(wi, "TimeSeconds", Value::Float(5.0));
    t.set(ai, "BodyClass", Value::Object(Some(body)));
    t.set(ai, "WorldInfo", Value::Object(Some(wi)));

    let fake_hit = Value::structure(fake_vec, vec![Value::Float(1.0), Value::Float(2.0), Value::Float(3.0)]);
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(ai, "AddHitLocation", vec![fake_hit]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("unexpected struct type"), "{message}"),
        other => panic!("expected VmError::Script for unrelated 3-float struct, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before, "zero writes on mismatched HitLocation struct type");
}

/// Sol r2 P2 (`l3_death_tail.rs:767`): a den's own root `WillowAIDenComponent` (whose `Owner`/`AI` is the den and
/// whose den points back to it via `AIComponent`) must be allowed to run `ClearState` when the den has no parent above
/// it, while a pawn component beneath the den, a nested den under a parent den, or a den without a matching component
/// link must still refuse write-free.
#[test]
fn clear_state_allows_dens_own_root_component_and_refuses_pawn_under_den() {
    let mut t = Toy::new(ParityMode::Off);
    let obj_k = PropKind::Object { class: t.object };
    let decl = |names: &mut ow_object::names::NameTable, name: &str, kind: PropKind| {
        PropertyDecl::new(names.intern(name), kind)
    };
    let actor_cls = t
        .vm
        .space
        .classes
        .define("Test.DenActorBase", Some(t.object), vec![decl(&mut t.vm.space.names, "Owner", obj_k.clone())])
        .unwrap();
    let den_cls = t
        .vm
        .space
        .classes
        .define(
            "WillowGame.PopulationOpportunityDen",
            Some(actor_cls),
            vec![decl(&mut t.vm.space.names, "AIComponent", obj_k.clone())],
        )
        .unwrap();
    let den_comp_cls = t
        .vm
        .space
        .classes
        .define(
            "WillowGame.WillowAIDenComponent",
            Some(t.willow_ai_comp),
            vec![decl(&mut t.vm.space.names, "Owner", obj_k.clone())],
        )
        .unwrap();
    let mind_cls = t
        .vm
        .space
        .classes
        .define(
            "Test.DenMemberMind",
            Some(actor_cls),
            vec![decl(&mut t.vm.space.names, "AIComponent", obj_k)],
        )
        .unwrap();

    // 1. Den's own root WillowAIDenComponent (den.AIComponent == den_comp, den.Owner == None) -> ALLOWED!
    let den = t.make(den_cls, "PopDen_Root");
    let den_comp = t.make(den_comp_cls, "DenComp_Root");
    let den_aidef = t.make(t.ai_def_cls, "AIDef_DenRoot");
    t.vm.space.heap.get_mut(den_aidef).unwrap().outer = Some(den_comp);
    t.set(den_comp, "AIDef", Value::Object(Some(den_aidef)));
    t.set(den_comp, "Owner", Value::Object(Some(den)));
    t.set(den_comp, "AI", Value::Interface(Some(den)));
    t.set(den, "AIComponent", Value::Object(Some(den_comp)));
    t.call_method(den_comp, "ClearState", vec![]).unwrap();
    assert_eq!(t.get(den_comp, "AIDef"), Value::Object(None), "den's own root component clears AIDef");

    // 2. Same den root component when the den itself sits under a parent den -> REFUSED write-free!
    let outer_den = t.make(den_cls, "PopDen_Parent");
    let den_aidef2 = t.make(t.ai_def_cls, "AIDef_DenNested");
    t.vm.space.heap.get_mut(den_aidef2).unwrap().outer = Some(den_comp);
    t.set(den_comp, "AIDef", Value::Object(Some(den_aidef2)));
    t.set(den, "Owner", Value::Object(Some(outer_den)));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(den_comp, "ClearState", vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_PARENT_NOT_READ);
        }
        other => panic!("expected NotRead when den has parent den above it, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert_eq!(t.get(den_comp, "AIDef"), Value::Object(Some(den_aidef2)));
    t.set(den, "Owner", Value::Object(None));

    // 3. Pawn component beneath the den (den.AIComponent == den_comp != pawn_comp) -> REFUSED write-free!
    let pawn_comp = t.make(t.willow_ai_comp, "AIComp_Pawn");
    let pawn_aidef = t.make(t.ai_def_cls, "AIDef_Pawn");
    t.vm.space.heap.get_mut(pawn_aidef).unwrap().outer = Some(pawn_comp);
    t.set(pawn_comp, "AIDef", Value::Object(Some(pawn_aidef)));
    let mind = t.make(mind_cls, "Mind_Pawn");
    t.set(mind, "AIComponent", Value::Object(Some(pawn_comp)));
    t.set(mind, "Owner", Value::Object(Some(den)));
    t.set(pawn_comp, "AI", Value::Interface(Some(mind)));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(pawn_comp, "ClearState", vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_PARENT_NOT_READ);
        }
        other => panic!("expected NotRead for pawn component beneath den, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
    assert_eq!(t.get(pawn_comp, "AIDef"), Value::Object(Some(pawn_aidef)));

    // 4. Den with unlinked/null AIComponent -> REFUSED write-free!
    t.set(den, "AIComponent", Value::Object(None));
    let before = t.vm.space.heap.committed_writes();
    match t.call_method(den_comp, "ClearState", vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(n.what.as_ref(), CLEAR_STATE_PARENT_NOT_READ);
        }
        other => panic!("expected NotRead when den.AIComponent is None, got {other:?}"),
    }
    assert_eq!(t.vm.space.heap.committed_writes(), before);
}

/// Sol r2 P2 (`l3_death_tail.rs:712, 797`): a skipped `Owner` tag on a resident ancestor leaves a null slot that must
/// NOT trick `ClearState` into thinking the parent chain ended; it must refuse with typed `NotRead` and zero writes.
#[test]
fn clear_state_refuses_skipped_owner_tag_with_zero_writes() {
    use ow_package::testkit::ints;

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-skipped-owner-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ObjectProperty", "ArrayProperty", "StructProperty"]);
        let obj = t.class("Object", 0);
        let tree_st = {
            let mut e = ow_package::testkit::Export::new(t.import("ScriptStruct"), "AITreeData", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", tree_st, "Resource", 0, obj);
        let ai_def = t.class("AIDefinition", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_def, "NodeList", "Struct", tree_st);
        let ai_comp = t.class("AIComponent", obj);
        t.prop("Object", ai_comp, "AIDef", 0, ai_def);
        t.prop("Object", ai_comp, "AI", 0, obj);
        let mind = t.class("OwnedMind", obj);
        t.prop("Object", mind, "Owner", 0, obj);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let mind_imp = t.p.add_import("Core", "Class", pkg, "OwnedMind");
        // Tag Owner with a malformed 1-byte ObjectProperty payload so DefStore skips it and leaves None in the slot.
        let mut body = ints(&[0]);
        body.extend(t.p.tag("Owner", "ObjectProperty", &[0x01]));
        body.extend_from_slice(&t.none);
        t.p.add_export(mind_imp, "Mind_SkippedOwner", body);
        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gbx.as_slice()), ("GD_SkippedOwner.upk", data.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let ai_comp_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let ai_def_cls = vm.find_class("GearboxFramework.AIDefinition").unwrap();
    let mind_cls = vm.find_class("GearboxFramework.OwnedMind").unwrap();
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(AI_CLEAR_STATE).unwrap(), AI_CLEAR_STATE).with_owner(ai_comp_cls),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let mind = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_SkippedOwner.Mind_SkippedOwner").unwrap())
        .unwrap()
        .unwrap();
    let p_owner = vm.space.prop(mind_cls, "Owner").unwrap();
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, mind, p_owner), "fixture must mark Mind.Owner as skipped");
    assert_eq!(vm.space.read(mind, PropAddr::scalar(p_owner)).unwrap(), &Value::Object(None));

    let comp = vm.instantiate(ai_comp_cls, "Comp_SkippedOwner").unwrap();
    let aidef = vm.instantiate(ai_def_cls, "AIDef_Private").unwrap();
    vm.space.heap.get_mut(aidef).unwrap().outer = Some(comp);
    let p_ad = vm.space.prop(ai_comp_cls, "AIDef").unwrap();
    let p_ai = vm.space.prop(ai_comp_cls, "AI").unwrap();
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(aidef))).unwrap();
    vm.space.write(comp, PropAddr::scalar(p_ai), Value::Object(Some(mind))).unwrap();

    let before = vm.space.heap.committed_writes();
    match vm.call(f_clear, Some(comp), vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(n.what.contains("Owner was skipped"), "{n}");
        }
        other => panic!("expected NotRead on skipped Owner tag, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before, "zero writes when Owner tag was skipped");
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(Some(aidef)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 P2 (`l3_death_tail.rs:946`, `ow-defs/src/store.rs`): when an archetype skipped `NodeList` and a child `AIDef`
/// export omits `NodeList`, `ClearState` must refuse with typed `NotRead` and zero writes; when another child export
/// validly overrides `NodeList`, `ClearState` succeeds.
#[test]
fn clear_state_refuses_inherited_skipped_aidef_node_list_and_allows_child_override() {
    use ow_package::testkit::{Export, ints};

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-inherited-skipped-nodelist-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ObjectProperty", "ArrayProperty", "StructProperty"]);
        let obj = t.class("Object", 0);
        let tree_st = {
            let mut e = Export::new(t.import("ScriptStruct"), "AITreeData", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", tree_st, "Resource", 0, obj);
        let ai_def = t.class("AIDefinition", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_def, "NodeList", "Struct", tree_st);
        let ai_comp = t.class("AIComponent", obj);
        t.prop("Object", ai_comp, "AIDef", 0, ai_def);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let ai_def_imp = t.p.add_import("Core", "Class", pkg, "AIDefinition");

        // Archetype export with skipped NodeList.
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("NodeList", "ArrayProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch = t.p.add_export(ai_def_imp, "AIDef_ArchSkipped", arch_body);

        // Child export over archetype that omits NodeList -> inherits skip mark.
        let mut inh_body = ints(&[0]);
        inh_body.extend_from_slice(&t.none);
        let mut child_inh = Export::new(ai_def_imp, "AIDef_ChildInherits", inh_body);
        child_inh.archetype = arch;
        t.p.add_export_with(child_inh);

        // Child export over archetype that overrides NodeList with a valid empty array -> clears inherited skip mark.
        let mut ovr_body = ints(&[0]);
        ovr_body.extend(t.p.array_tag("NodeList", 0, &[]));
        ovr_body.extend_from_slice(&t.none);
        let mut child_ovr = Export::new(ai_def_imp, "AIDef_ChildOverrides", ovr_body);
        child_ovr.archetype = arch;
        t.p.add_export_with(child_ovr);

        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gbx.as_slice()), ("GD_InheritedSkipAI.upk", data.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let ai_comp_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let ai_def_cls = vm.find_class("GearboxFramework.AIDefinition").unwrap();
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(AI_CLEAR_STATE).unwrap(), AI_CLEAR_STATE).with_owner(ai_comp_cls),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let p_nodes = vm.space.prop(ai_def_cls, "NodeList").unwrap();
    let p_ad = vm.space.prop(ai_comp_cls, "AIDef").unwrap();

    let child_inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_InheritedSkipAI.AIDef_ChildInherits").unwrap())
        .unwrap()
        .unwrap();
    assert!(!vm.defs.is_skipped(&vm.space, child_inh, p_nodes), "child export itself did not tag NodeList");
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, child_inh, p_nodes),
        "child must inherit skipped NodeList from archetype"
    );

    let comp = vm.instantiate(ai_comp_cls, "Comp_InheritedSkip").unwrap();
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(child_inh))).unwrap();
    let before = vm.space.heap.committed_writes();
    match vm.call(f_clear, Some(comp), vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(n.what.contains("AIDef.NodeList was skipped"), "{n}");
        }
        other => panic!("expected NotRead on inherited skipped AIDef.NodeList, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before, "zero writes on inherited skipped AIDef.NodeList");
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(Some(child_inh)));

    // Child that validly overrides NodeList with an empty array succeeds and clears AIDef.
    let child_ovr = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_InheritedSkipAI.AIDef_ChildOverrides").unwrap())
        .unwrap()
        .unwrap();
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, child_ovr, p_nodes),
        "valid child override clears inherited skip mark"
    );
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(child_ovr))).unwrap();
    vm.call(f_clear, Some(comp), vec![]).unwrap();
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(None));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r3 P2 (Finding 1): when a base CDO (`Default__AIDefinition`) skips `NodeList` and a derived CDO
/// (`Default__DerivedAIDefinition`) supplies a valid empty `NodeList`, the derived CDO and exports inheriting it must
/// clear the inherited skip mark so `ClearState` proceeds cleanly; a sibling subclass whose CDO does not override
/// `NodeList` keeps the inherited skip mark and refuses write-free.
#[test]
fn clear_state_clears_inherited_skip_when_derived_cdo_overrides_base_cdo() {
    use ow_package::testkit::ints;

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-derived-cdo-override-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ObjectProperty", "ArrayProperty", "StructProperty"]);
        let obj = t.class("Object", 0);
        let tree_st = {
            let mut e = ow_package::testkit::Export::new(t.import("ScriptStruct"), "AITreeData", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", tree_st, "Resource", 0, obj);
        let ai_def = t.class("AIDefinition", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_def, "NodeList", "Struct", tree_st);
        let derived_ai_def = t.class("DerivedAIDefinition", ai_def);
        let still_skipped_ai_def = t.class("StillSkippedAIDefinition", ai_def);
        let ai_comp = t.class("AIComponent", obj);
        t.prop("Object", ai_comp, "AIDef", 0, ai_def);

        // Base CDO skips NodeList (malformed 1-byte ArrayProperty payload).
        let mut base_cdo = ints(&[0]);
        base_cdo.extend(t.p.tag("NodeList", "ArrayProperty", &[0x01]));
        base_cdo.extend_from_slice(&t.none);
        t.p.add_export(ai_def, "Default__AIDefinition", base_cdo);

        // Derived CDO overrides NodeList with a clean empty array.
        let mut derived_cdo = ints(&[0]);
        derived_cdo.extend(t.p.array_tag("NodeList", 0, &[]));
        derived_cdo.extend_from_slice(&t.none);
        t.p.add_export(derived_ai_def, "Default__DerivedAIDefinition", derived_cdo);

        // Sibling CDO omits NodeList (inherits base CDO skip).
        let mut sibling_cdo = ints(&[0]);
        sibling_cdo.extend_from_slice(&t.none);
        t.p.add_export(still_skipped_ai_def, "Default__StillSkippedAIDefinition", sibling_cdo);

        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let derived_imp = t.p.add_import("Core", "Class", pkg, "DerivedAIDefinition");
        let sibling_imp = t.p.add_import("Core", "Class", pkg, "StillSkippedAIDefinition");

        let mut empty = ints(&[0]);
        empty.extend_from_slice(&t.none);
        t.p.add_export(derived_imp, "AIDef_InheritsCleanDerived", empty.clone());
        t.p.add_export(sibling_imp, "AIDef_InheritsSkippedBase", empty);
        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gbx.as_slice()), ("GD_DerivedCdoAI.upk", data.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let ai_comp_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let derived_cls = vm.find_class("GearboxFramework.DerivedAIDefinition").unwrap();
    let sibling_cls = vm.find_class("GearboxFramework.StillSkippedAIDefinition").unwrap();
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(AI_CLEAR_STATE).unwrap(), AI_CLEAR_STATE).with_owner(ai_comp_cls),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let p_nodes = vm.space.prop(derived_cls, "NodeList").unwrap();
    let p_nodes_sib = vm.space.prop(sibling_cls, "NodeList").unwrap();
    let p_ad = vm.space.prop(ai_comp_cls, "AIDef").unwrap();

    let clean_export = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_DerivedCdoAI.AIDef_InheritsCleanDerived").unwrap())
        .unwrap()
        .unwrap();
    let base_cdo = vm.defs.class_default(&mut vm.space, "GearboxFramework.AIDefinition").unwrap();
    let derived_cdo = vm.defs.class_default(&mut vm.space, "GearboxFramework.DerivedAIDefinition").unwrap();
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, base_cdo, p_nodes), "base CDO keeps skip taint");
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, derived_cdo, p_nodes),
        "derived CDO clean override clears base CDO skip taint"
    );
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, clean_export, p_nodes),
        "export inheriting derived CDO must not carry base CDO skip taint"
    );

    let comp = vm.instantiate(ai_comp_cls, "Comp_DerivedCdo").unwrap();
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(clean_export))).unwrap();
    vm.call(f_clear, Some(comp), vec![]).unwrap();
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(None));

    // Sibling export whose CDO did NOT override NodeList still inherits the base CDO skip and refuses write-free.
    let skipped_export = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_DerivedCdoAI.AIDef_InheritsSkippedBase").unwrap())
        .unwrap()
        .unwrap();
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, skipped_export, p_nodes_sib),
        "sibling export inheriting un-overridden base CDO must stay tainted"
    );
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(skipped_export))).unwrap();
    let before = vm.space.heap.committed_writes();
    match vm.call(f_clear, Some(comp), vec![]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(n.what.contains("AIDef.NodeList was skipped"), "{n}");
        }
        other => panic!("expected NotRead for sibling inheriting skipped base CDO, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r3 P2 (Finding 2): a `NodeList` array element whose declared `Action` field is malformed (silently dropped by
/// the nested struct decoder, leaving null in the slot) must mark `NodeList` tainted in `is_skipped_or_inherited`
/// (both when overriding a skipped archetype AND on a standalone object) so `ClearState` refuses write-free with
/// `NotRead` instead of seeing a default null `Action`.
#[test]
fn clear_state_refuses_partially_decoded_node_list_with_malformed_nested_action() {
    use ow_package::testkit::{Export, ints};

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-partial-nodelist-action-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ObjectProperty", "ArrayProperty", "StructProperty"]);
        let obj = t.class("Object", 0);
        let tree_st = {
            let mut e = Export::new(t.import("ScriptStruct"), "AITreeData", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", tree_st, "Resource", 0, obj);
        t.prop("Object", tree_st, "Action", 0, obj);
        let ai_def = t.class("AIDefinition", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_def, "NodeList", "Struct", tree_st);
        let ai_comp = t.class("AIComponent", obj);
        t.prop("Object", ai_comp, "AIDef", 0, ai_def);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let ai_def_imp = t.p.add_import("Core", "Class", pkg, "AIDefinition");

        // Base archetype with top-level skipped NodeList.
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("NodeList", "ArrayProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch = t.p.add_export(ai_def_imp, "AIDef_BaseSkipped", arch_body);

        // One AITreeData element whose declared `Action` ObjectProperty tag has a malformed 1-byte payload.
        let mut bad_elem = Vec::new();
        bad_elem.extend(t.p.tag("Action", "ObjectProperty", &[0x01]));
        bad_elem.extend_from_slice(&t.none);
        let mut bad_body = ints(&[0]);
        bad_body.extend(t.p.array_tag("NodeList", 1, &bad_elem));
        bad_body.extend_from_slice(&t.none);

        // 1. Child over skipped archetype with malformed nested Action -> must NOT clear inherited skip!
        let mut child_bad = Export::new(ai_def_imp, "AIDef_ChildBadAction", bad_body.clone());
        child_bad.archetype = arch;
        t.p.add_export_with(child_bad);

        // 2. Standalone object (no base skip) with malformed nested Action -> must ALSO be marked tainted!
        t.p.add_export(ai_def_imp, "AIDef_StandaloneBadAction", bad_body);

        // 3. Child over skipped archetype with cleanly decoded AITreeData element (valid null Action & Resource).
        let mut clean_elem = Vec::new();
        clean_elem.extend(t.p.object_tag("Action", 0));
        clean_elem.extend(t.p.object_tag("Resource", 0));
        clean_elem.extend_from_slice(&t.none);
        let mut clean_body = ints(&[0]);
        clean_body.extend(t.p.array_tag("NodeList", 1, &clean_elem));
        clean_body.extend_from_slice(&t.none);
        let mut child_clean = Export::new(ai_def_imp, "AIDef_ChildCleanAction", clean_body);
        child_clean.archetype = arch;
        t.p.add_export_with(child_clean);

        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gbx.as_slice()), ("GD_PartialNodeList.upk", data.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let ai_comp_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let ai_def_cls = vm.find_class("GearboxFramework.AIDefinition").unwrap();
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(AI_CLEAR_STATE).unwrap(), AI_CLEAR_STATE).with_owner(ai_comp_cls),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let p_nodes = vm.space.prop(ai_def_cls, "NodeList").unwrap();
    let p_ad = vm.space.prop(ai_comp_cls, "AIDef").unwrap();
    let comp = vm.instantiate(ai_comp_cls, "Comp_PartialNodeList").unwrap();

    for path in [
        "GD_PartialNodeList.AIDef_ChildBadAction",
        "GD_PartialNodeList.AIDef_StandaloneBadAction",
    ] {
        let aidef = vm
            .defs
            .find(&mut vm.space, &ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap();
        assert!(
            vm.defs.is_skipped_or_inherited(&vm.space, aidef, p_nodes),
            "{path}: malformed nested Action must taint NodeList"
        );
        vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(aidef))).unwrap();
        let before = vm.space.heap.committed_writes();
        match vm.call(f_clear, Some(comp), vec![]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{path}: {n}");
                assert!(n.what.contains("AIDef.NodeList was skipped"), "{path}: {n}");
            }
            other => panic!("{path}: expected NotRead on malformed nested Action, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), before, "{path}: zero writes");
        assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(Some(aidef)));
    }

    // Clean child element clears inherited base skip and allows ClearState to clear AIDef.
    let child_clean = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_PartialNodeList.AIDef_ChildCleanAction").unwrap())
        .unwrap()
        .unwrap();
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, child_clean, p_nodes),
        "cleanly decoded NodeList element clears inherited skip"
    );
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(child_clean))).unwrap();
    vm.call(f_clear, Some(comp), vec![]).unwrap();
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(None));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r4 P2: a malformed `Action` tag inside `AITreeData`'s cached struct defaults must be tracked per field slot,
/// carried into each `NodeList` element decoded from those defaults, and cleared ONLY when an element explicitly
/// decodes `Action` cleanly:
/// - `NodeList` elements that omit `Action` (whether overriding a skipped archetype or standalone) stay tainted so
///   `ClearState` refuses write-free with `NotRead`;
/// - `NodeList` elements that explicitly decode a valid `Action` clear the inherited default skip and allow
///   `ClearState` to clear `AIDef`.
#[test]
fn clear_state_refuses_node_list_inheriting_malformed_struct_default_action() {
    use ow_package::testkit::{Export, ints};

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-struct-default-action-skip-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ObjectProperty", "ArrayProperty", "StructProperty"]);
        let obj = t.class("Object", 0);
        // ScriptStruct `AITreeData` with a default tag stream whose `Action` tag is malformed (1-byte ObjectProperty).
        let mut default_tags = Vec::new();
        default_tags.extend(t.p.tag("Action", "ObjectProperty", &[0x01]));
        default_tags.extend_from_slice(&t.none);
        let tree_st = ow_package::testkit::reflect::toy_struct(&mut t, obj, "AITreeData", Some(&default_tags));
        t.prop("Object", tree_st, "Resource", 0, obj);
        t.prop("Object", tree_st, "Action", 0, obj);
        let ai_def = t.class("AIDefinition", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_def, "NodeList", "Struct", tree_st);
        let ai_comp = t.class("AIComponent", obj);
        t.prop("Object", ai_comp, "AIDef", 0, ai_def);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let ai_def_imp = t.p.add_import("Core", "Class", pkg, "AIDefinition");

        // Base archetype with top-level skipped NodeList.
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("NodeList", "ArrayProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch = t.p.add_export(ai_def_imp, "AIDef_BaseSkipped", arch_body);

        // Element omitting `Action` (only sets `Resource = None`): inherits malformed `Action` from struct defaults.
        let mut omit_elem = Vec::new();
        omit_elem.extend(t.p.object_tag("Resource", 0));
        omit_elem.extend_from_slice(&t.none);
        let mut omit_body = ints(&[0]);
        omit_body.extend(t.p.array_tag("NodeList", 1, &omit_elem));
        omit_body.extend_from_slice(&t.none);

        // 1. Child over skipped archetype omitting `Action` -> must NOT clear archetype skip!
        let mut child_omit = Export::new(ai_def_imp, "AIDef_ChildOmitAction", omit_body.clone());
        child_omit.archetype = arch;
        t.p.add_export_with(child_omit);

        // 2. Standalone object (no archetype skip) omitting `Action` -> must ALSO be tainted!
        t.p.add_export(ai_def_imp, "AIDef_StandaloneOmitAction", omit_body);

        // 3. Child over skipped archetype explicitly decoding valid `Action = None` -> clears default skip AND base skip!
        let mut explicit_elem = Vec::new();
        explicit_elem.extend(t.p.object_tag("Action", 0));
        explicit_elem.extend(t.p.object_tag("Resource", 0));
        explicit_elem.extend_from_slice(&t.none);
        let mut explicit_body = ints(&[0]);
        explicit_body.extend(t.p.array_tag("NodeList", 1, &explicit_elem));
        explicit_body.extend_from_slice(&t.none);
        let mut child_explicit = Export::new(ai_def_imp, "AIDef_ChildExplicitAction", explicit_body);
        child_explicit.archetype = arch;
        t.p.add_export_with(child_explicit);

        // 4. Multi-element NodeList: element 0 omits `Action` (tainted), element 1 explicitly sets `Action` (clean)
        //    -> whole array MUST remain tainted (element 1 must not clear element 0's skip!).
        let mut mixed_elems = Vec::new();
        mixed_elems.extend_from_slice(&omit_elem);
        mixed_elems.extend_from_slice(&explicit_elem);
        let mut mixed_body = ints(&[0]);
        mixed_body.extend(t.p.array_tag("NodeList", 2, &mixed_elems));
        mixed_body.extend_from_slice(&t.none);
        t.p.add_export(ai_def_imp, "AIDef_MixedOmitThenExplicit", mixed_body);

        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gbx.as_slice()), ("GD_StructDefaultSkip.upk", data.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let ai_comp_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let ai_def_cls = vm.find_class("GearboxFramework.AIDefinition").unwrap();
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(AI_CLEAR_STATE).unwrap(), AI_CLEAR_STATE).with_owner(ai_comp_cls),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let p_nodes = vm.space.prop(ai_def_cls, "NodeList").unwrap();
    let p_ad = vm.space.prop(ai_comp_cls, "AIDef").unwrap();
    let comp = vm.instantiate(ai_comp_cls, "Comp_StructDefaultSkip").unwrap();

    for path in [
        "GD_StructDefaultSkip.AIDef_ChildOmitAction",
        "GD_StructDefaultSkip.AIDef_StandaloneOmitAction",
        "GD_StructDefaultSkip.AIDef_MixedOmitThenExplicit",
    ] {
        let aidef = vm
            .defs
            .find(&mut vm.space, &ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap();
        assert!(
            vm.defs.is_skipped_or_inherited(&vm.space, aidef, p_nodes),
            "{path}: omitted Action inheriting malformed struct default must taint NodeList"
        );
        vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(aidef))).unwrap();
        let before = vm.space.heap.committed_writes();
        match vm.call(f_clear, Some(comp), vec![]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{path}: {n}");
                assert!(n.what.contains("AIDef.NodeList was skipped"), "{path}: {n}");
            }
            other => panic!("{path}: expected NotRead on omitted Action from malformed struct defaults, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), before, "{path}: zero writes");
        assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(Some(aidef)));
    }

    // Explicit valid `Action` on the element clears the inherited struct-default skip (and base archetype skip).
    let child_explicit = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_StructDefaultSkip.AIDef_ChildExplicitAction").unwrap())
        .unwrap()
        .unwrap();
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, child_explicit, p_nodes),
        "explicit valid Action clears inherited struct-default skip"
    );
    vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(child_explicit))).unwrap();
    vm.call(f_clear, Some(comp), vec![]).unwrap();
    assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(None));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r5 P2: a rejected `AITreeData` struct default stream (missing terminating `None` tag after a malformed
/// `Action` tag) leaves fallback zero defaults AND marks the struct's defaults unread (`unindexed = true` in Off)
/// so a `NodeList` element inheriting from it cannot clear archetype/CDO taint and `ClearState` refuses `NotRead`
/// with zero writes; meanwhile a 52-byte header-only `ScriptStruct` (no default bytes) stays untainted.
#[test]
fn clear_state_refuses_node_list_with_rejected_unterminated_struct_default_stream() {
    use ow_package::testkit::{Export, ints};

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l3-rejected-struct-defaults-{}-{}",
        std::process::id(),
        NEXT_PKG.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ObjectProperty", "ArrayProperty", "StructProperty"]);
        let obj = t.class("Object", 0);
        // ScriptStruct `AITreeData` with malformed `Action` tag and NO terminating `None` (rejected stream).
        let rejected_tags = t.p.tag("Action", "ObjectProperty", &[0x01]);
        let tree_st = ow_package::testkit::reflect::toy_struct(&mut t, obj, "AITreeData", Some(&rejected_tags));
        t.prop("Object", tree_st, "Resource", 0, obj);
        t.prop("Object", tree_st, "Action", 0, obj);
        // Header-only 52-byte ScriptStruct (empty default slice, 0 bytes after header) must remain untainted.
        let clean_st = ow_package::testkit::reflect::toy_struct(&mut t, obj, "HeaderOnlyTreeData", Some(&[]));
        t.prop("Object", clean_st, "Resource", 0, obj);
        t.prop("Object", clean_st, "Action", 0, obj);
        let ai_def = t.class("AIDefinition", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_def, "NodeList", "Struct", tree_st);
        let clean_def = t.class("CleanHeaderOnlyDef", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, clean_def, "NodeList", "Struct", clean_st);
        let ai_comp = t.class("AIComponent", obj);
        t.prop("Object", ai_comp, "AIDef", 0, ai_def);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let ai_def_imp = t.p.add_import("Core", "Class", pkg, "AIDefinition");
        let clean_def_imp = t.p.add_import("Core", "Class", pkg, "CleanHeaderOnlyDef");

        // Base archetype with top-level skipped NodeList.
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("NodeList", "ArrayProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch = t.p.add_export(ai_def_imp, "AIDef_BaseSkipped", arch_body);

        // Element omitting `Action`.
        let mut omit_elem = Vec::new();
        omit_elem.extend(t.p.object_tag("Resource", 0));
        omit_elem.extend_from_slice(&t.none);
        let mut omit_body = ints(&[0]);
        omit_body.extend(t.p.array_tag("NodeList", 1, &omit_elem));
        omit_body.extend_from_slice(&t.none);

        let mut child_omit = Export::new(ai_def_imp, "AIDef_ChildRejectedDefaults", omit_body.clone());
        child_omit.archetype = arch;
        t.p.add_export_with(child_omit);
        t.p.add_export(ai_def_imp, "AIDef_StandaloneRejectedDefaults", omit_body);

        // Header-only 52-byte struct element omitting `Action` must stay clean (not falsely tainted).
        let mut clean_body = ints(&[0]);
        clean_body.extend(t.p.array_tag("NodeList", 1, &omit_elem));
        clean_body.extend_from_slice(&t.none);
        t.p.add_export(clean_def_imp, "CleanDef_HeaderOnly", clean_body);

        t.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gbx.as_slice()), ("GD_RejectedStructDefaults.upk", data.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let ai_comp_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let ai_def_cls = vm.find_class("GearboxFramework.AIDefinition").unwrap();
    let clean_def_cls = vm.find_class("GearboxFramework.CleanHeaderOnlyDef").unwrap();
    let f_clear = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(AI_CLEAR_STATE).unwrap(), AI_CLEAR_STATE).with_owner(ai_comp_cls),
        )
        .unwrap();
    vm.register_native_for(f_clear, Rc::new(ai_clear_state)).unwrap();

    let p_nodes = vm.space.prop(ai_def_cls, "NodeList").unwrap();
    let p_ad = vm.space.prop(ai_comp_cls, "AIDef").unwrap();
    let comp = vm.instantiate(ai_comp_cls, "Comp_RejectedDefaults").unwrap();

    for path in [
        "GD_RejectedStructDefaults.AIDef_ChildRejectedDefaults",
        "GD_RejectedStructDefaults.AIDef_StandaloneRejectedDefaults",
    ] {
        let aidef = vm
            .defs
            .find(&mut vm.space, &ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap();
        assert!(
            vm.defs.is_skipped_or_inherited(&vm.space, aidef, p_nodes),
            "{path}: rejected struct default stream must taint NodeList"
        );
        vm.space.write(comp, PropAddr::scalar(p_ad), Value::Object(Some(aidef))).unwrap();
        let before = vm.space.heap.committed_writes();
        match vm.call(f_clear, Some(comp), vec![]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{path}: {n}");
                assert!(n.what.contains("AIDef.NodeList was skipped"), "{path}: {n}");
            }
            other => panic!("{path}: expected NotRead on rejected struct default stream, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), before, "{path}: zero writes");
        assert_eq!(vm.space.read(comp, PropAddr::scalar(p_ad)).unwrap(), &Value::Object(Some(aidef)));
    }

    // Header-only 52-byte ScriptStruct remains clean.
    let clean_nodes = vm.space.prop(clean_def_cls, "NodeList").unwrap();
    let clean_obj = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_RejectedStructDefaults.CleanDef_HeaderOnly").unwrap())
        .unwrap()
        .unwrap();
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, clean_obj, clean_nodes),
        "52-byte header-only ScriptStruct (0 default bytes) must remain clean"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
