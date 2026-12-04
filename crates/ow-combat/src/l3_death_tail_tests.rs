//! Synthetic tests for `l3_death_tail` (`#843`, `#841` section 3, `NATIVE_AI_MELEE.md`, `NATIVE_AI_AWARENESS.md`;
//! UNVERIFIED in the running game).

use std::cell::Cell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use super::*;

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

        let mut def_cls = |path: &str, sup: ClassId, fields: Vec<(&str, PropKind)>, native: bool| -> ClassId {
            let props = fields.into_iter().map(|(n, k)| decl(&mut space.names, n, k)).collect();
            let id = space.classes.define(path, Some(sup), props).unwrap();
            if native {
                let _ = space.classes.mark_native(id);
            }
            id
        };

        let actor = def_cls("Engine.Actor", object, vec![("bDeleteMe", PropKind::Bool)], true);
        let pawn = def_cls("Engine.Pawn", actor, vec![], true);
        let gbx_pawn = def_cls("GearboxFramework.GearboxPawn", pawn, vec![], true);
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
                ("BalanceDefinitionState", PropKind::Struct(bal_state_struct)),
                ("MyWillowMind", obj.clone()),
                ("bInjured", PropKind::Byte { enum_: None }),
            ],
            true,
        );
        let vehicle = def_cls("WillowGame.WillowVehicle", pawn, vec![], true);
        let ai_balance = def_cls(
            "WillowGame.AIPawnBalanceDefinition",
            object,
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
            ],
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
        let willow_mind = def_cls("WillowGame.WillowMind", gbx_mind, vec![], true);
        let ai_comp = def_cls(
            "GearboxFramework.AIComponent",
            object,
            vec![
                ("AI", PropKind::Interface { class: object }),
                ("AIDef", obj.clone()),
                ("CurrentTarget", obj.clone()),
                ("CurrentState", PropKind::Struct(current_state_struct)),
                ("Targets", objs.clone()),
            ],
            true,
        );
        let willow_ai_comp = def_cls(
            "WillowGame.WillowAIComponent",
            ai_comp,
            vec![
                ("TargetLeader", PropKind::Interface { class: object }),
                ("FormationLeader", PropKind::Interface { class: object }),
            ],
            true,
        );

        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );

        // Declare native functions on their owning classes.
        let mut declare = |path: &str, owner: ClassId, params: Vec<(&str, PropKind)>, ret: Option<PropKind>| {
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
            vm.declare_function(d).unwrap()
        };

        declare(IS_CHARMED, willow_pawn, vec![], Some(PropKind::Bool));
        declare(PAWN_IS_CHAMPION, pawn, vec![], Some(PropKind::Bool));
        declare(AI_PAWN_IS_CHAMPION, ai_pawn, vec![], Some(PropKind::Bool));
        declare(VEHICLE_IS_CHAMPION, vehicle, vec![], Some(PropKind::Bool));
        declare(
            GET_TECH_DEATH_INDEX,
            willow_pawn,
            vec![("DamageType", obj.clone())],
            Some(PropKind::Int),
        );
        declare(
            PLAY_TECH_DEATH,
            willow_pawn,
            vec![("DamageType", obj.clone())],
            Some(PropKind::Bool),
        );
        declare(
            GEARBOX_ACTIVATE_EVENT_RULE,
            gbx_mind,
            vec![("EventName", PropKind::Name)],
            Some(PropKind::Bool),
        );
        declare(
            WILLOW_ACTIVATE_EVENT_RULE,
            willow_mind,
            vec![("EventName", PropKind::Name)],
            Some(PropKind::Bool),
        );
        declare(CHECK_INJURED, ai_pawn, vec![], None);
        declare(AI_SET_TARGET, ai_comp, vec![("NewTarget", obj.clone())], None);
        declare(AI_CLEAR_STATE, ai_comp, vec![], None);
        declare(WILLOW_AI_CLEAR_STATE, willow_ai_comp, vec![], None);

        // Bind GetHealth / GetMaxHealth on WillowPawn for CheckInjured tests.
        let health = Rc::new(Cell::new(100.0f32));
        let max_health = Rc::new(Cell::new(100.0f32));
        let hf = declare("WillowGame.WillowPawn.GetHealth", willow_pawn, vec![], Some(PropKind::Float));
        let mhf = declare(
            "WillowGame.WillowPawn.GetMaxHealth",
            willow_pawn,
            vec![],
            Some(PropKind::Float),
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
        assert_eq!(t.call(IS_CHARMED, p, vec![]).unwrap(), Value::Bool(false));
        assert_eq!(t.vm.space.heap.committed_writes(), before, "pure read");

        t.set(p, "CharmedParent", Value::Object(Some(parent)));
        assert_eq!(t.call(IS_CHARMED, p, vec![]).unwrap(), Value::Bool(true));
    }
}

#[test]
fn is_champion_delegates_to_targetable_rule_and_refuses_unread_vehicle() {
    let mut t = Toy::new(ParityMode::Off);
    for (cls, name) in [
        (t.pawn, "P"),
        (t.gbx_pawn, "GP"),
        (t.willow_pawn, "WP"),
        (t.player_pawn, "WPP"),
    ] {
        let o = t.make(cls, name);
        assert_eq!(t.call(PAWN_IS_CHAMPION, o, vec![]).unwrap(), Value::Bool(false));
    }

    let ai = t.make(t.ai_pawn, "Bullymong");
    assert_eq!(t.call(AI_PAWN_IS_CHAMPION, ai, vec![]).unwrap(), Value::Bool(false));

    let bal = t.make(t.ai_balance, "BalDef");
    let st = t.make_struct(t.bal_state_struct, &[("BalanceDefinition", Value::Object(Some(bal)))]);
    t.set(ai, "BalanceDefinitionState", st);
    assert_eq!(t.call(AI_PAWN_IS_CHAMPION, ai, vec![]).unwrap(), Value::Bool(false));

    t.set(bal, "Champion", Value::Bool(true));
    assert_eq!(t.call(AI_PAWN_IS_CHAMPION, ai, vec![]).unwrap(), Value::Bool(true));

    let veh = t.make(t.vehicle, "Runner");
    match t.call(VEHICLE_IS_CHAMPION, veh, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead for WillowVehicle.IsChampion, got {other:?}"),
    }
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

    // Normal kill with default ForceTechDeathIndex=255 -> writes 255 and returns false cleanly.
    t.set(pawn, "bGibbed", Value::Bool(false));
    t.set(pawn, "ForceTechDeathIndex", Value::Byte(255));
    let dt_fire = t.make(t.dt_cls, "DT_Fire");
    t.set(dt_fire, "DamageType", Value::Byte(1));
    let td0 = t.make_struct(
        t.tech_death_struct,
        &[("DamageTypeTriggers", Value::Array(Rc::new(vec![Value::Object(Some(dt_fire))])))],
    );
    t.set(death, "TechDeaths", Value::Array(Rc::new(vec![td0])));
    assert_eq!(
        t.call(PLAY_TECH_DEATH, pawn, vec![Value::Object(Some(dt_normal))]).unwrap(),
        Value::Bool(false)
    );
    assert_eq!(t.get(pawn, "ForceTechDeathIndex"), Value::Byte(255));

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

    // AIComponent with bound AI and non-None AIDef -> NotRead.
    let ai_def = t.make(t.object, "AIDef_0");
    t.set(comp, "AI", Value::Interface(Some(mind)));
    t.set(comp, "AIDef", Value::Object(Some(ai_def)));
    match t.call(WILLOW_ACTIVATE_EVENT_RULE, mind, vec![died.clone()]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead for populated AIComponent, got {other:?}"),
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

    // ClearState on idle WillowAIComponent clears self-pointing TargetLeader / FormationLeader cleanly.
    t.set(comp, "TargetLeader", Value::Interface(Some(comp)));
    t.set(comp, "FormationLeader", Value::Interface(Some(comp)));
    assert_eq!(t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]).unwrap(), Value::None);
    assert_eq!(t.get(comp, "TargetLeader"), Value::Interface(None));
    assert_eq!(t.get(comp, "FormationLeader"), Value::Interface(None));

    // ClearState with non-empty CurrentState refuses NotRead with zero writes.
    let state_obj = t.make(t.object, "ActionObj");
    let cs = t.make_struct(t.current_state_struct, &[("State", Value::Object(Some(state_obj)))]);
    t.set(comp, "CurrentState", cs);
    match t.call(WILLOW_AI_CLEAR_STATE, comp, vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead on ClearState with active CurrentState, got {other:?}"),
    }
}

#[test]
fn non_resident_receivers_and_reference_mode_are_handled_cleanly() {
    let mut t = Toy::new(ParityMode::Off);
    let short_pawn = t
        .vm
        .space
        .alloc_stand_in(t.ai_pawn, "ShortPawn", Origin::Default { class: t.ai_pawn })
        .unwrap();
    for path in [IS_CHARMED, AI_PAWN_IS_CHAMPION, PLAY_TECH_DEATH, CHECK_INJURED] {
        match t.call(path, short_pawn, vec![]) {
            Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead, "{path}: {n}"),
            other => panic!("expected NotRead for non-resident receiver on {path}, got {other:?}"),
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
        AI_SET_TARGET,
        AI_CLEAR_STATE,
        WILLOW_AI_CLEAR_STATE,
    ] {
        assert!(!r.vm.has_native(path), "Reference must not bind {path}");
    }
}
