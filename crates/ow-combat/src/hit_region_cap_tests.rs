//! NATIVE_LINKS_3_4_TAIL.md section 11 and NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md section 3 on invented
//! classes (AGENTS.md rule 9: the class and field names are the packages'; every value is invented). AI-assisted
//! (Claude Code / Antigravity).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::combat_music::member;

use super::*;

struct Fx {
    vm: Vm,
    vector: StructId,
    gore_trigger: StructId,
    reaction: StructId,
    pawn: ObjRef,
    helper: ObjRef,
    region: ObjRef,
    world_info: ObjRef,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn decl_arr(vm: &mut Vm, name: &str, kind: PropKind, dim: i32) -> PropertyDecl {
    let mut d = PropertyDecl::new(vm.space.names.intern(name), kind);
    d.array_dim = dim;
    d
}

fn fx() -> Fx {
    let space = ObjectSpace::new();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let cls_kind = PropKind::Class { meta: object };
    let objects = PropKind::Array(Box::new(o.clone()));
    let classes = PropKind::Array(Box::new(cls_kind.clone()));
    let floats = PropKind::Array(Box::new(PropKind::Float));

    let vec_props = vec![
        decl(&mut vm, "X", PropKind::Float),
        decl(&mut vm, "Y", PropKind::Float),
        decl(&mut vm, "Z", PropKind::Float),
    ];
    let vector = vm.space.classes.define_struct("Core.Object.Vector", None, vec_props).unwrap();

    let wi_props = vec![decl(&mut vm, "TimeSeconds", PropKind::Float)];
    vm.space.classes.define("Engine.WorldInfo", Some(object), wi_props).unwrap();

    let actor_props = vec![
        decl(&mut vm, "GeneratedEvents", objects.clone()),
        decl(&mut vm, "bIsWillowInteractiveObject", PropKind::Bool),
        decl(&mut vm, "bNetDirty", PropKind::Bool),
        decl(&mut vm, "WorldInfo", o.clone()),
        decl(&mut vm, "Location", PropKind::Struct(vector)),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();

    // Controllers (all 12 cooked classes).
    let ctrl_props = vec![decl(&mut vm, "bIsPlayer", PropKind::Bool)];
    let controller = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
    let ai_ctrl = vm.space.classes.define("Engine.AIController", Some(controller), vec![]).unwrap();
    let pc = vm.space.classes.define("Engine.PlayerController", Some(controller), vec![]).unwrap();
    vm.space.classes.define("Engine.Admin", Some(pc), vec![]).unwrap();
    vm.space.classes.define("Engine.DebugCameraController", Some(pc), vec![]).unwrap();
    let game_pc = vm.space.classes.define("GameFramework.GamePlayerController", Some(pc), vec![]).unwrap();
    let gbx_ai = vm.space.classes.define("GearboxFramework.GearboxAIController", Some(ai_ctrl), vec![]).unwrap();
    let gbx_mind = vm.space.classes.define("GearboxFramework.GearboxMind", Some(gbx_ai), vec![]).unwrap();
    let gbx_pc = vm.space.classes.define("GearboxFramework.GearboxPlayerController", Some(game_pc), vec![]).unwrap();

    let mind_props = vec![decl(&mut vm, "MyWillowPawn", o.clone())];
    vm.space.classes.define("WillowGame.WillowMind", Some(gbx_mind), mind_props).unwrap();

    let recent_event_props = vec![
        decl(&mut vm, "DamageTypeDefinition", o.clone()),
        decl(&mut vm, "DamageLocation", PropKind::Struct(vector)),
        decl(&mut vm, "TotalDamageForDamageType", PropKind::Float),
        decl(&mut vm, "DamageEventFlags", PropKind::Byte { enum_: None }),
        decl(&mut vm, "bDirty", PropKind::Bool),
        decl(&mut vm, "DamageTime", PropKind::Float),
        decl(&mut vm, "DamagedActor", o.clone()),
    ];
    let recent_event_ty = vm
        .space
        .classes
        .define_struct("WillowGame.WillowDamageTypeDefinition.PlayerRecentDamageEventData", None, recent_event_props)
        .unwrap();
    let wpc_props = vec![
        decl_arr(&mut vm, "RecentDamageEvents", PropKind::Struct(recent_event_ty), 6),
        decl(&mut vm, "CurrentPlayerRecentDamageEventIndex", PropKind::Int),
    ];
    let wpc = vm.space.classes.define("WillowGame.WillowPlayerController", Some(gbx_pc), wpc_props).unwrap();
    vm.space.classes.define("WillowGame.WillowPendingLevelPlayerController", Some(wpc), vec![]).unwrap();

    // Pawns, vehicles, and interactive objects (3 IHitRegionConsumer families).
    let pawn_props = vec![decl(&mut vm, "Controller", o.clone())];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let vehicle = vm.space.classes.define("Engine.Vehicle", Some(pawn), vec![]).unwrap();
    let consumer_props = |vm: &mut Vm| {
        vec![
            decl(vm, "MyHitRegionHelper", o.clone()),
            decl(vm, "HitRegionHealthScaleAttribute", PropKind::Float),
        ]
    };
    let props = consumer_props(&mut vm);
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), props).unwrap();
    let ai_pawn_props = vec![decl(&mut vm, "PlayerMaster", o.clone())];
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), ai_pawn_props).unwrap();
    let props = consumer_props(&mut vm);
    vm.space.classes.define("WillowGame.WillowVehicle", Some(vehicle), props).unwrap();
    let props = consumer_props(&mut vm);
    vm.space.classes.define("WillowGame.WillowInteractiveObject", Some(actor), props).unwrap();

    // Damage types & definitions.
    let dtd = vm.space.classes.define("WillowGame.DamageTypeDefinition", Some(object), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowDamageTypeDefinition", Some(dtd), vec![]).unwrap();
    let dt_base = vm.space.classes.define("Engine.DamageType", Some(object), vec![]).unwrap();
    let dt_bullet = vm.space.classes.define("WillowGame.WillowDmgSource_Bullet", Some(dt_base), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowDmgSource_Pistol", Some(dt_bullet), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowDmgSource_Melee", Some(dt_base), vec![]).unwrap();

    // SequenceEvent + SeqEvent_TakeHitRegionDamage.
    let seq_props = vec![
        decl(&mut vm, "bEnabled", PropKind::Bool),
        decl(&mut vm, "bPlayerOnly", PropKind::Bool),
    ];
    let seq_event = vm.space.classes.define("Engine.SequenceEvent", Some(object), seq_props).unwrap();
    let hr_ev_props = vec![
        decl(&mut vm, "MinDamageAmount", PropKind::Float),
        decl(&mut vm, "DamageThreshold", PropKind::Float),
        decl(&mut vm, "UsePercentOfMaxHealthLimit", PropKind::Bool),
        decl(&mut vm, "DamageTypes", classes.clone()),
        decl(&mut vm, "DamageTypeDefinitions", objects.clone()),
        decl(&mut vm, "IgnoreDamageTypes", classes),
        decl(&mut vm, "IgnoreDamageTypeDefinitions", objects.clone()),
        decl(&mut vm, "DamageHitRegion", o.clone()),
        decl(&mut vm, "CurrentDamage", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.SeqEvent_TakeHitRegionDamage", Some(seq_event), hr_ev_props).unwrap();

    let props = vec![decl(&mut vm, "BehaviorSequences", objects.clone())];
    vm.space.classes.define("GearboxFramework.BehaviorProviderDefinition", Some(object), props).unwrap();

    let props = vec![
        decl(&mut vm, "BodyHitRegion", o.clone()),
        decl(&mut vm, "Damage", PropKind::Float),
        decl(&mut vm, "RecentDamage", PropKind::Float),
        decl(&mut vm, "bHasGored", PropKind::Bool),
        decl(&mut vm, "LastPctHealthForRunDamageTriggeredBehaviors", floats.clone()),
        decl(&mut vm, "LastPctHealthForRunHealingTriggeredBehaviors", floats),
    ];
    let record = vm.space.classes.define_struct("WillowGame.HitRegionHelper.HitRegionDamage", None, props).unwrap();
    let props = vec![decl(&mut vm, "HitRegionDamageList", PropKind::Array(Box::new(PropKind::Struct(record))))];
    vm.space.classes.define("WillowGame.HitRegionHelper", Some(object), props).unwrap();

    let gore_props = vec![
        decl(&mut vm, "DamageTypeTrigger", o.clone()),
        decl(&mut vm, "DamageSourceTrigger", cls_kind),
        decl(&mut vm, "HealthPctDamageThreshold", PropKind::Float),
    ];
    let gore_trigger =
        vm.space.classes.define_struct("WillowGame.BodyHitRegionDefinition.GoreTriggerData", None, gore_props).unwrap();
    let props = vec![
        decl(&mut vm, "bOnlyTriggeredOnOwnerDeath", PropKind::Bool),
        decl(&mut vm, "PercentOfHealthTrigger", PropKind::Float),
        decl(&mut vm, "bDamageThreshold", PropKind::Bool),
        decl(&mut vm, "bRepeatableEvent", PropKind::Bool),
        decl(&mut vm, "DamageTriggers", PropKind::Array(Box::new(PropKind::Struct(gore_trigger)))),
    ];
    let reaction = vm.space.classes.define_struct("WillowGame.BodyHitRegionDefinition.DamageReactionData", None, props).unwrap();
    let reactions = PropKind::Array(Box::new(PropKind::Struct(reaction)));
    let mut props = Vec::new();
    for f in ["bTrackDamage", "bScaleHealthWithAttribute", "bUseIndependentHealth", "bShowDamageNumbers"] {
        props.push(decl(&mut vm, f, PropKind::Bool));
    }
    for f in ["OwnerHealthPercent", "PercentOfMaxHealthLimit"] {
        props.push(decl(&mut vm, f, PropKind::Float));
    }
    props.push(decl(&mut vm, "AllowedDamageTypes", objects.clone()));
    props.push(decl(&mut vm, "DamageTriggeredReactions", reactions.clone()));
    props.push(decl(&mut vm, "HealingTriggeredReactions", reactions));
    props.push(decl(&mut vm, "RegionDeathBehaviors", objects));
    props.push(decl(&mut vm, "BehaviorProviderDefinition", o));
    vm.space.classes.define("WillowGame.BodyHitRegionDefinition", Some(object), props).unwrap();

    let mut make = |path: &str| {
        let c = vm.space.classes.by_path(path).unwrap();
        vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    };
    let (pawn, helper, region, world_info) = (
        make("WillowGame.WillowPawn"),
        make("WillowGame.HitRegionHelper"),
        make("WillowGame.BodyHitRegionDefinition"),
        make("Engine.WorldInfo"),
    );
    let mut x = Fx { vm, vector, gore_trigger, reaction, pawn, helper, region, world_info };
    x.set(x.pawn, "MyHitRegionHelper", Value::Object(Some(x.helper)));
    x.set(x.region, "bTrackDamage", Value::Bool(true));
    x
}

impl Fx {
    fn class(&self, path: &str) -> ClassId {
        self.vm.space.classes.by_path(path).unwrap()
    }
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.class(path);
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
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
    fn get_elem(&self, o: ObjRef, name: &str, idx: u32) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::element(p, idx)).unwrap().clone()
    }
    fn vec3(&self, xyz: [f32; 3]) -> Value {
        let mut v = self.vm.space.classes.default_value(&PropKind::Struct(self.vector)).unwrap();
        with_field(&self.vm, &mut v, "X", Value::Float(xyz[0])).unwrap();
        with_field(&self.vm, &mut v, "Y", Value::Float(xyz[1])).unwrap();
        with_field(&self.vm, &mut v, "Z", Value::Float(xyz[2])).unwrap();
        v
    }
    fn hit(&mut self, d: f32, max: f32) -> Result<f32, VmError> {
        let (pawn, region) = (self.pawn, self.region);
        cap(&mut self.vm, pawn, region, None, None, d, max, max)
    }
    fn hit_by(&mut self, d: f32, max: f32, instigator: Option<ObjRef>, t: Option<ObjRef>) -> Result<f32, VmError> {
        let (pawn, region) = (self.pawn, self.region);
        cap(&mut self.vm, pawn, region, instigator, t, d, max, max)
    }
    #[allow(clippy::too_many_arguments)]
    fn hit_full(
        &mut self,
        victim: ObjRef,
        d: f32,
        health: f32,
        max: f32,
        instigator: Option<ObjRef>,
        t: Option<ObjRef>,
        dt: Option<ClassId>,
        loc: Option<[f32; 3]>,
    ) -> Result<f32, VmError> {
        let region = self.region;
        cap_with(&mut self.vm, victim, region, instigator, t, dt, loc, d, health, max)
    }
    fn reaction_entry(&self, trigger: f32, threshold: bool, only_death: bool, triggers: Vec<Value>) -> Value {
        let mut v = self.vm.space.classes.default_value(&PropKind::Struct(self.reaction)).unwrap();
        with_field(&self.vm, &mut v, "PercentOfHealthTrigger", Value::Float(trigger)).unwrap();
        with_field(&self.vm, &mut v, "bDamageThreshold", Value::Bool(threshold)).unwrap();
        with_field(&self.vm, &mut v, "bOnlyTriggeredOnOwnerDeath", Value::Bool(only_death)).unwrap();
        with_field(&self.vm, &mut v, "DamageTriggers", Value::array(triggers)).unwrap();
        v
    }
    fn gore_trigger_entry(&self, pct: f32, dtd: Option<ObjRef>, src: Option<ClassId>) -> Value {
        let mut v = self.vm.space.classes.default_value(&PropKind::Struct(self.gore_trigger)).unwrap();
        with_field(&self.vm, &mut v, "HealthPctDamageThreshold", Value::Float(pct)).unwrap();
        with_field(&self.vm, &mut v, "DamageTypeTrigger", Value::Object(dtd)).unwrap();
        with_field(&self.vm, &mut v, "DamageSourceTrigger", Value::Class(src)).unwrap();
        v
    }
    /// The record's (Damage, RecentDamage, bHasGored), None with no record.
    fn record_of(&self, helper: ObjRef) -> Option<(f32, f32, bool)> {
        let Value::Array(list) = self.get(helper, "HitRegionDamageList") else { panic!() };
        let e = list.first()?;
        let f = |n: &str| member(&self.vm, e, n, "t").unwrap().0;
        let num = |n: &str| if let Value::Float(v) = f(n) { v } else { panic!() };
        Some((num("Damage"), num("RecentDamage"), f("bHasGored") == Value::Bool(true)))
    }
    fn record(&self) -> Option<(f32, f32, bool)> {
        self.record_of(self.helper)
    }
    fn writes(&self) -> u64 {
        self.vm.space.heap.committed_writes()
    }
}

fn not_ported(r: Result<f32, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            n.what.to_string()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_clear_track_flag_or_no_helper_is_nothing() {
    let mut x = fx();
    x.set(x.region, "bTrackDamage", Value::Bool(false));
    let before = x.writes();
    assert_eq!(x.hit(30.0, 100.0).unwrap(), 30.0);
    assert_eq!(x.writes(), before);
    x.set(x.region, "bTrackDamage", Value::Bool(true));
    x.set(x.pawn, "MyHitRegionHelper", Value::Object(None));
    let before = x.writes();
    assert_eq!(x.hit(30.0, 100.0).unwrap(), 30.0);
    assert_eq!(x.writes(), before);
}

#[test]
fn an_unlimited_region_keeps_the_damage_and_sums_the_record() {
    let mut x = fx();
    assert_eq!(x.hit(30.0, 100.0).unwrap(), 30.0);
    assert_eq!(x.record(), Some((30.0, 30.0, false)));
    assert_eq!(x.hit(20.0, 100.0).unwrap(), 20.0);
    assert_eq!(x.record(), Some((50.0, 50.0, false)), "the same record, summed");
}

#[test]
fn a_limit_of_a_half_caps_at_the_share_then_takes_nothing() {
    let mut x = fx();
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(0.5));
    assert_eq!(x.hit(60.0, 100.0).unwrap(), 50.0, "M = 50: the hit takes what is left");
    let (damage, _, gored) = x.record().unwrap();
    assert_eq!((damage, gored), (50.0, true), "spent: the region's death sets Damage to M");
    assert_eq!(x.hit(10.0, 100.0).unwrap(), 0.0, "the next hit: nothing left");
}

// ---- HR1: 3-family IHitRegionConsumer dispatch + GetHealthValuesForOwner -------------------------------------------

#[test]
fn consumer_families_vehicle_interactive_object_and_non_consumer_noop() {
    let mut x = fx();
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(0.5));

    // Non-consumer actors (plain Pawn / Actor) are exact write-free no-ops.
    for cls in ["Engine.Pawn", "Engine.Actor"] {
        let other = x.make(cls);
        let before = x.writes();
        assert_eq!(x.hit_full(other, 60.0, 100.0, 100.0, None, None, None, None).unwrap(), 60.0);
        assert_eq!(x.writes(), before, "{cls} writes nothing");
    }

    // WillowVehicle (extends Pawn) is a consumer.
    let veh = x.make("WillowGame.WillowVehicle");
    let v_helper = x.make("WillowGame.HitRegionHelper");
    x.set(veh, "MyHitRegionHelper", Value::Object(Some(v_helper)));
    assert_eq!(x.hit_full(veh, 60.0, 100.0, 100.0, None, None, None, None).unwrap(), 50.0);
    assert_eq!(x.record_of(v_helper), Some((50.0, 50.0, true)));

    // WillowInteractiveObject with bIsWillowInteractiveObject == true uses owner health.
    let io = x.make("WillowGame.WillowInteractiveObject");
    let io_helper = x.make("WillowGame.HitRegionHelper");
    x.set(io, "MyHitRegionHelper", Value::Object(Some(io_helper)));
    x.set(io, "bIsWillowInteractiveObject", Value::Bool(true));
    assert_eq!(x.hit_full(io, 60.0, 100.0, 100.0, None, None, None, None).unwrap(), 50.0);
    assert_eq!(x.record_of(io_helper), Some((50.0, 50.0, true)));

    // WillowInteractiveObject with bIsWillowInteractiveObject == false resolves health as (0, 0) (M = 0).
    let io_false = x.make("WillowGame.WillowInteractiveObject");
    let io_false_helper = x.make("WillowGame.HitRegionHelper");
    x.set(io_false, "MyHitRegionHelper", Value::Object(Some(io_false_helper)));
    x.set(io_false, "bIsWillowInteractiveObject", Value::Bool(false));
    assert_eq!(x.hit_full(io_false, 60.0, 100.0, 100.0, None, None, None, None).unwrap(), 60.0);
    assert_eq!(x.record_of(io_false_helper), Some((0.0, 0.0, false)));
}

// ---- HR2: SeqEvent_TakeHitRegionDamage 6 gates + CurrentDamage + Kismet NotPorted ----------------------------------

#[test]
fn kismet_event_six_gates_subthreshold_accumulation_and_threshold_not_ported() {
    let mut x = fx();
    let ev = x.make("WillowGame.SeqEvent_TakeHitRegionDamage");
    x.set(x.pawn, "GeneratedEvents", Value::array(vec![Value::Object(Some(ev))]));
    let dtd_a = x.make("WillowGame.WillowDamageTypeDefinition");
    let dtd_b = x.make("WillowGame.WillowDamageTypeDefinition");
    let dt_bullet = x.class("WillowGame.WillowDmgSource_Bullet");
    let dt_melee = x.class("WillowGame.WillowDmgSource_Melee");
    let other_region = x.make("WillowGame.BodyHitRegionDefinition");
    let ai_ctrl = x.make("Engine.AIController");
    let player_ctrl = x.make("Engine.PlayerController");
    x.set(player_ctrl, "bIsPlayer", Value::Bool(true));

    // Gate 2: bEnabled == false -> skipped, CurrentDamage untouched.
    x.set(ev, "bEnabled", Value::Bool(false));
    x.set(ev, "DamageThreshold", Value::Float(10.0));
    assert_eq!(x.hit(20.0, 100.0).unwrap(), 20.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));

    // Gate 3: (int)FinalDamage < MinDamageAmount (4.9 truncates to 4 < 5) -> skipped.
    x.set(ev, "bEnabled", Value::Bool(true));
    x.set(ev, "MinDamageAmount", Value::Float(5.0));
    assert_eq!(x.hit(4.9, 100.0).unwrap(), 4.9);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));

    // Gate 4: DamageTypes / IgnoreDamageTypes / DamageHitRegion.
    x.set(ev, "MinDamageAmount", Value::Float(0.0));
    x.set(ev, "DamageTypes", Value::array(vec![Value::Class(Some(dt_bullet))]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, None, Some(dt_melee), None).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));
    x.set(ev, "DamageTypes", Value::array(vec![]));
    x.set(ev, "IgnoreDamageTypes", Value::array(vec![Value::Class(Some(dt_melee))]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, None, Some(dt_melee), None).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));
    x.set(ev, "IgnoreDamageTypes", Value::array(vec![]));
    x.set(ev, "DamageHitRegion", Value::Object(Some(other_region)));
    assert_eq!(x.hit(10.0, 100.0).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));
    x.set(ev, "DamageHitRegion", Value::Object(Some(x.region)));

    // Gate 5: DamageTypeDefinitions / IgnoreDamageTypeDefinitions.
    x.set(ev, "DamageTypeDefinitions", Value::array(vec![Value::Object(Some(dtd_a))]));
    assert_eq!(x.hit_by(10.0, 100.0, None, Some(dtd_b)).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));
    x.set(ev, "DamageTypeDefinitions", Value::array(vec![]));
    x.set(ev, "IgnoreDamageTypeDefinitions", Value::array(vec![Value::Object(Some(dtd_a))]));
    assert_eq!(x.hit_by(10.0, 100.0, None, Some(dtd_a)).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));
    x.set(ev, "IgnoreDamageTypeDefinitions", Value::array(vec![]));

    // Gate 6: bPlayerOnly filters out None and AI instigators.
    x.set(ev, "bPlayerOnly", Value::Bool(true));
    assert_eq!(x.hit_by(10.0, 100.0, None, None).unwrap(), 10.0);
    assert_eq!(x.hit_by(10.0, 100.0, Some(ai_ctrl), None).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));

    // All 6 gates pass, sub-threshold (6.9 truncates to 6 < 10 - 0.001): accumulates CurrentDamage = 6.0.
    assert_eq!(x.hit_by(6.9, 100.0, Some(player_ctrl), None).unwrap(), 6.9);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(6.0));

    // Next hit pushes CurrentDamage to 6 + 4 = 10 >= 10 - 0.001: NotPorted(KISMET) with zero writes!
    let before = x.writes();
    assert_eq!(not_ported(x.hit_by(4.0, 100.0, Some(player_ctrl), None)), KISMET);
    assert_eq!(x.writes(), before);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(6.0), "CurrentDamage unchanged on refusal");

    // UsePercentOfMaxHealthLimit on Pawn: target = max_health * PercentOfMaxHealthLimit (100 * 0.25 = 25).
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(0.25));
    x.set(ev, "UsePercentOfMaxHealthLimit", Value::Bool(true));
    x.set(ev, "CurrentDamage", Value::Float(0.0));
    // Reset helper record so limit cap doesn't block this fresh sub-threshold test.
    x.set(x.helper, "HitRegionDamageList", Value::array(vec![]));
    assert_eq!(x.hit_by(10.0, 100.0, Some(player_ctrl), None).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(10.0));
    let before = x.writes();
    assert_eq!(not_ported(x.hit_by(15.0, 100.0, Some(player_ctrl), None)), KISMET);
    assert_eq!(x.writes(), before);
}

// ---- HR3: DamageTriggers filtering before NotPorted ----------------------------------------------------------------

#[test]
fn damage_triggers_filter_and_owner_death_threshold_override_before_not_ported() {
    let mut x = fx();
    let dtd_a = x.make("WillowGame.WillowDamageTypeDefinition");
    let dtd_b = x.make("WillowGame.WillowDamageTypeDefinition");
    let dt_bullet = x.class("WillowGame.WillowDmgSource_Bullet");
    let dt_pistol = x.class("WillowGame.WillowDmgSource_Pistol");
    let dt_melee = x.class("WillowGame.WillowDmgSource_Melee");

    // 90% trigger does not fire at 10%.
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![x.reaction_entry(0.9, false, false, vec![])]));
    assert_eq!(x.hit(10.0, 100.0).unwrap(), 10.0);

    // 10% trigger with non-matching DamageTriggers (wrong DamageTypeTrigger, wrong DamageSourceTrigger, or too-high pct) passes!
    let t_wrong_type = x.gore_trigger_entry(0.05, Some(dtd_a), None);
    let t_wrong_src = x.gore_trigger_entry(0.05, None, Some(dt_melee));
    let t_high_pct = x.gore_trigger_entry(0.95, None, None);
    let react = x.reaction_entry(0.1, false, false, vec![t_wrong_type, t_wrong_src, t_high_pct]);
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, Some(dtd_b), Some(dt_pistol), None).unwrap(), 10.0);

    // Matching DamageTriggers (dt_pistol is child of dt_bullet, dtd_a matches, pct <= recent_fraction) stops with NotPorted!
    let t_match = x.gore_trigger_entry(0.1, Some(dtd_a), Some(dt_bullet));
    let react = x.reaction_entry(0.1, false, false, vec![t_match]);
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react]));
    let before = x.writes();
    assert!(not_ported(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, Some(dtd_a), Some(dt_pistol), None)).starts_with(BEHAVIORS));
    assert_eq!(x.writes(), before);

    // bOnlyTriggeredOnOwnerDeath ignores bDamageThreshold (fires even though before == 0.2 >= trigger 0.1) only on death!
    let react_death = x.reaction_entry(0.1, true, true, vec![]);
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react_death]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 50.0, 100.0, None, None, None, None).unwrap(), 10.0, "not dying -> skipped");
    let before = x.writes();
    assert!(not_ported(x.hit_full(x.pawn, 10.0, 10.0, 100.0, None, None, None, None)).starts_with(BEHAVIORS));
    assert_eq!(x.writes(), before);
}

// ---- HR4 & HR5: RegionDeathBehaviors null-skipping + OnRegionDeath NotPorted ---------------------------------------

#[test]
fn a_lethal_hit_skips_null_death_behaviors_and_non_null_or_sequences_are_not_ported() {
    let mut x = fx();
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(0.5));

    // Non-null RegionDeathBehaviors: NotPorted, nothing written.
    let behaviour = x.make("Core.Object");
    x.set(x.region, "RegionDeathBehaviors", Value::array(vec![Value::Object(None), Value::Object(Some(behaviour))]));
    let before = x.writes();
    assert!(not_ported(x.hit(60.0, 100.0)).starts_with(BEHAVIORS));
    assert_eq!((x.writes(), x.record()), (before, None));

    // A provider holding sequences: NotPorted.
    x.set(x.region, "RegionDeathBehaviors", Value::array(vec![Value::Object(None), Value::Object(None)]));
    let provider = x.make("GearboxFramework.BehaviorProviderDefinition");
    let sequence = x.make("Core.Object");
    x.set(provider, "BehaviorSequences", Value::array(vec![Value::Object(Some(sequence))]));
    x.set(x.region, "BehaviorProviderDefinition", Value::Object(Some(provider)));
    let before = x.writes();
    assert!(not_ported(x.hit(60.0, 100.0)).starts_with(BEHAVIORS));
    assert_eq!(x.writes(), before);

    // An unloaded provider: NotPorted.
    let class = x.class("GearboxFramework.BehaviorProviderDefinition");
    let lazy = x.vm.space.alloc_stand_in(class, "Lazy", Origin::Default { class }).unwrap();
    x.set(x.region, "BehaviorProviderDefinition", Value::Object(Some(lazy)));
    let before = x.writes();
    assert!(not_ported(x.hit(60.0, 100.0)).contains("not loaded"));
    assert_eq!(x.writes(), before);

    // Only null entries in RegionDeathBehaviors + empty BehaviorSequences: death goes through and sets bHasGored.
    x.set(provider, "BehaviorSequences", Value::array(vec![]));
    x.set(x.region, "BehaviorProviderDefinition", Value::Object(Some(provider)));
    assert_eq!(x.hit(60.0, 100.0).unwrap(), 50.0);
    assert_eq!(x.record(), Some((50.0, 50.0, true)));
}

// ---- HR6: Exhaustive 12-class Controller damage-number dispatch + RecentDamageEvents[6] ----------------------------

#[test]
fn independent_region_twelve_class_controller_dispatch_and_recent_damage_ring_buffer() {
    let mut x = fx();
    x.set(x.region, "bUseIndependentHealth", Value::Bool(true));
    x.set(x.region, "OwnerHealthPercent", Value::Float(0.5));
    x.set(x.region, "bShowDamageNumbers", Value::Bool(true));

    // All 9 non-Willow Controller classes are exact write-free no-ops for damage numbers.
    for cls in [
        "Engine.Controller",
        "Engine.AIController",
        "Engine.PlayerController",
        "Engine.Admin",
        "Engine.DebugCameraController",
        "GameFramework.GamePlayerController",
        "GearboxFramework.GearboxAIController",
        "GearboxFramework.GearboxMind",
        "GearboxFramework.GearboxPlayerController",
    ] {
        let ctrl = x.make(cls);
        assert_eq!(x.hit_by(1.0, 100.0, Some(ctrl), None).unwrap(), 0.0, "{cls}");
    }

    // WillowMind without MyWillowPawn, with non-WillowAIPawn, or with PlayerMaster == None is a no-op.
    let mind = x.make("WillowGame.WillowMind");
    assert_eq!(x.hit_by(1.0, 100.0, Some(mind), None).unwrap(), 0.0);
    let plain_pawn = x.make("WillowGame.WillowPawn");
    x.set(mind, "MyWillowPawn", Value::Object(Some(plain_pawn)));
    assert_eq!(x.hit_by(1.0, 100.0, Some(mind), None).unwrap(), 0.0);
    let ai_pawn = x.make("WillowGame.WillowAIPawn");
    x.set(mind, "MyWillowPawn", Value::Object(Some(ai_pawn)));
    assert_eq!(x.hit_by(1.0, 100.0, Some(mind), None).unwrap(), 0.0);

    // WillowPlayerController without WorldInfo stops with NotPorted(DAMAGE_NUMBERS) and zero writes.
    let wpc = x.make("WillowGame.WillowPlayerController");
    let before = x.writes();
    assert_eq!(not_ported(x.hit_by(5.0, 100.0, Some(wpc), None)), DAMAGE_NUMBERS);
    assert_eq!(x.writes(), before);

    // Wire WorldInfo and Location on victim; test insert, Location fallback, coalescing, forwarding, wrap-around, full drop.
    x.set(wpc, "WorldInfo", Value::Object(Some(x.world_info)));
    x.set(x.world_info, "TimeSeconds", Value::Float(10.0));
    let owner_loc = x.vec3([11.0, 22.0, 33.0]);
    x.set(x.pawn, "Location", owner_loc);
    let wdtd = x.make("WillowGame.WillowDamageTypeDefinition");
    let plain_dtd = x.make("WillowGame.DamageTypeDefinition");

    // 1. Insert into slot 0 with HitLocation == (0,0,0) -> substitutes Owner.Location (11, 22, 33).
    assert_eq!(x.hit_full(x.pawn, 7.0, 100.0, 100.0, Some(wpc), Some(wdtd), None, Some([0.0, 0.0, 0.0])).unwrap(), 0.0);
    assert_eq!(x.get(wpc, "CurrentPlayerRecentDamageEventIndex"), Value::Int(1));
    assert_eq!(x.get(wpc, "bNetDirty"), Value::Bool(true));
    let s0 = x.get_elem(wpc, "RecentDamageEvents", 0);
    assert_eq!(member(&x.vm, &s0, "bDirty", "t").unwrap().0, Value::Bool(true));
    assert_eq!(member(&x.vm, &s0, "TotalDamageForDamageType", "t").unwrap().0, Value::Float(7.0));
    assert_eq!(member(&x.vm, &s0, "DamageTime", "t").unwrap().0, Value::Float(10.0));
    assert_eq!(member(&x.vm, &s0, "DamageTypeDefinition", "t").unwrap().0, Value::Object(Some(wdtd)));
    assert_eq!(member(&x.vm, &s0, "DamagedActor", "t").unwrap().0, Value::Object(Some(x.pawn)));
    let loc0 = member(&x.vm, &s0, "DamageLocation", "t").unwrap().0;
    assert_eq!(member(&x.vm, &loc0, "X", "t").unwrap().0, Value::Float(11.0));
    assert_eq!(member(&x.vm, &loc0, "Y", "t").unwrap().0, Value::Float(22.0));
    assert_eq!(member(&x.vm, &loc0, "Z", "t").unwrap().0, Value::Float(33.0));

    // 2. WillowMind forwarding via PlayerMaster within 0.2s coalesces into slot 0 without advancing index!
    x.set(ai_pawn, "PlayerMaster", Value::Object(Some(wpc)));
    x.set(x.world_info, "TimeSeconds", Value::Float(10.15));
    assert_eq!(x.hit_full(x.pawn, 3.0, 100.0, 100.0, Some(mind), Some(wdtd), None, Some([1.0, 2.0, 3.0])).unwrap(), 0.0);
    assert_eq!(x.get(wpc, "CurrentPlayerRecentDamageEventIndex"), Value::Int(1), "coalesced, index unchanged");
    let s0 = x.get_elem(wpc, "RecentDamageEvents", 0);
    assert_eq!(member(&x.vm, &s0, "TotalDamageForDamageType", "t").unwrap().0, Value::Float(10.0));

    // 3. Past 0.2s window with non-WillowDamageTypeDefinition (casts to None) inserts into slot 1 with explicit HitLocation.
    x.set(x.world_info, "TimeSeconds", Value::Float(10.5));
    assert_eq!(x.hit_full(x.pawn, 4.0, 100.0, 100.0, Some(wpc), Some(plain_dtd), None, Some([4.0, 5.0, 6.0])).unwrap(), 0.0);
    assert_eq!(x.get(wpc, "CurrentPlayerRecentDamageEventIndex"), Value::Int(2));
    let s1 = x.get_elem(wpc, "RecentDamageEvents", 1);
    assert_eq!(member(&x.vm, &s1, "DamageTypeDefinition", "t").unwrap().0, Value::Object(None));
    assert_eq!(member(&x.vm, &s1, "TotalDamageForDamageType", "t").unwrap().0, Value::Float(4.0));
    let loc1 = member(&x.vm, &s1, "DamageLocation", "t").unwrap().0;
    assert_eq!(member(&x.vm, &loc1, "X", "t").unwrap().0, Value::Float(4.0));

    // 4. Fill slots 2..5 (wrapping index 5 -> 0), then slot 0 is dirty -> full buffer drops without overwriting slot 0.
    for step in 0..4 {
        let t = 11.0 + (step as f32);
        x.set(x.world_info, "TimeSeconds", Value::Float(t));
        assert_eq!(x.hit_full(x.pawn, 1.0, 100.0, 100.0, Some(wpc), Some(wdtd), None, Some([1.0, 0.0, 0.0])).unwrap(), 0.0);
    }
    assert_eq!(x.get(wpc, "CurrentPlayerRecentDamageEventIndex"), Value::Int(0), "wrapped 5 -> 0");
    x.set(x.world_info, "TimeSeconds", Value::Float(20.0));
    x.set(wpc, "bNetDirty", Value::Bool(false));
    assert_eq!(x.hit_full(x.pawn, 9.0, 100.0, 100.0, Some(wpc), Some(wdtd), None, Some([9.0, 0.0, 0.0])).unwrap(), 0.0);
    assert_eq!(x.get(wpc, "bNetDirty"), Value::Bool(false), "full buffer dropped with zero controller writes");
    let s0 = x.get_elem(wpc, "RecentDamageEvents", 0);
    assert_eq!(member(&x.vm, &s0, "TotalDamageForDamageType", "t").unwrap().0, Value::Float(10.0), "slot 0 untouched");

    // 5. WillowPendingLevelPlayerController uses the exact same WPC ring-buffer rule.
    let pending = x.make("WillowGame.WillowPendingLevelPlayerController");
    x.set(pending, "WorldInfo", Value::Object(Some(x.world_info)));
    assert_eq!(x.hit_full(x.pawn, 2.0, 100.0, 100.0, Some(pending), Some(wdtd), None, Some([1.0, 2.0, 3.0])).unwrap(), 0.0);
    assert_eq!(x.get(pending, "CurrentPlayerRecentDamageEventIndex"), Value::Int(1));
}

#[test]
fn a_damage_type_the_region_does_not_allow_does_nothing() {
    let mut x = fx();
    let allowed = x.make("Core.Object");
    let other = x.make("Core.Object");
    x.set(x.region, "AllowedDamageTypes", Value::array(vec![Value::Object(Some(allowed))]));
    assert_eq!(x.hit_by(30.0, 100.0, None, Some(other)).unwrap(), 0.0);
    assert_eq!(x.hit_by(30.0, 100.0, None, Some(allowed)).unwrap(), 30.0);
}

#[test]
fn a_mistyped_field_is_a_data_error() {
    let mut x = fx();
    // A helper whose list is not of structs.
    let object = x.class("Core.Object");
    let props = vec![decl(&mut x.vm, "HitRegionDamageList", PropKind::Array(Box::new(PropKind::Int)))];
    x.vm.space.classes.define("Test.BadHelper", Some(object), props).unwrap();
    let helper = x.make("Test.BadHelper");
    x.set(x.pawn, "MyHitRegionHelper", Value::Object(Some(helper)));
    assert!(matches!(x.hit(10.0, 100.0), Err(VmError::Script { .. })));
}

/// Review r1 of #822, item 5: NaN or overflow in the inputs or computed totals is a data error, and nothing is written
/// into `HitRegionDamageList`.
#[test]
fn non_finite_inputs_or_overflow_are_data_errors_and_write_nothing() {
    // NaN damage: refuses before writing a record.
    let mut x = fx();
    let before = x.writes();
    assert!(matches!(x.hit(f32::NAN, 100.0), Err(VmError::Script { .. })));
    assert_eq!(x.writes(), before);
    assert_eq!(x.record(), None);

    // Overflowing region share `m` (`max_health * limit`).
    let mut x = fx();
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(2.0));
    let before = x.writes();
    assert!(matches!(x.hit(10.0, f32::MAX), Err(VmError::Script { .. })));
    assert_eq!(x.writes(), before);
    assert_eq!(x.record(), None);

    // Seed a valid record, then overflow `damage0 + d` and `recent0 + d` and test NaN in `damage0` / `recent0`.
    let mut x = fx();
    assert_eq!(x.hit(10.0, 100.0).unwrap(), 10.0);
    let list_val = x.get(x.helper, "HitRegionDamageList");
    let Value::Array(items) = list_val else { panic!() };
    let mut items = (*items).clone();
    with_field(&x.vm, &mut items[0], "Damage", Value::Float(f32::MAX)).unwrap();
    with_field(&x.vm, &mut items[0], "RecentDamage", Value::Float(10.0)).unwrap();
    x.set(x.helper, "HitRegionDamageList", Value::array(items.clone()));
    let before = x.writes();
    assert!(matches!(x.hit(f32::MAX, 100.0), Err(VmError::Script { .. })), "damage0 + d overflows");
    assert_eq!(x.writes(), before);

    // NaN in existing record's `Damage` or `RecentDamage`.
    with_field(&x.vm, &mut items[0], "Damage", Value::Float(f32::NAN)).unwrap();
    x.set(x.helper, "HitRegionDamageList", Value::array(items.clone()));
    let before = x.writes();
    assert!(matches!(x.hit(10.0, 100.0), Err(VmError::Script { .. })), "NaN damage0");
    assert_eq!(x.writes(), before);

    with_field(&x.vm, &mut items[0], "Damage", Value::Float(10.0)).unwrap();
    with_field(&x.vm, &mut items[0], "RecentDamage", Value::Float(f32::INFINITY)).unwrap();
    x.set(x.helper, "HitRegionDamageList", Value::array(items));
    let before = x.writes();
    assert!(matches!(x.hit(10.0, 100.0), Err(VmError::Script { .. })), "Inf recent0");
    assert_eq!(x.writes(), before);
}

/// Pre-Sol audit regressions (#962):
/// 1. An unloaded `BehaviorProviderDefinition` is not touched on non-lethal hits (only checked at region death).
/// 2. An unloaded non-Willow `Controller` instigator on an independent region is a zero-read no-op (not refused).
#[test]
fn audit_lazy_provider_on_non_lethal_hit_and_lazy_non_willow_controller_noop() {
    let mut x = fx();
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(0.5));
    let prov_cls = x.class("GearboxFramework.BehaviorProviderDefinition");
    let lazy_prov = x.vm.space.alloc_stand_in(prov_cls, "LazyProv", Origin::Default { class: prov_cls }).unwrap();
    x.set(x.region, "BehaviorProviderDefinition", Value::Object(Some(lazy_prov)));

    // 1. Non-lethal hit (10 < 50): succeeds without touching lazy BehaviorProviderDefinition.
    assert_eq!(x.hit(10.0, 100.0).unwrap(), 10.0);
    // Lethal hit (40 more -> 50 >= 50): now checks lazy BehaviorProviderDefinition and refuses NotPorted write-free.
    let before = x.writes();
    assert!(not_ported(x.hit(40.0, 100.0)).contains("not loaded"));
    assert_eq!(x.writes(), before);

    // 2. Independent region with bShowDamageNumbers = true and an unloaded non-Willow Engine.Controller stand-in:
    // exact no-op (no property read on the non-Willow controller), D becomes 0.0.
    let mut x2 = fx();
    x2.set(x2.region, "bUseIndependentHealth", Value::Bool(true));
    x2.set(x2.region, "OwnerHealthPercent", Value::Float(1.0));
    x2.set(x2.region, "bShowDamageNumbers", Value::Bool(true));
    let ctrl_cls = x2.class("Engine.Controller");
    let lazy_ctrl = x2.vm.space.alloc_stand_in(ctrl_cls, "LazyCtrl", Origin::Default { class: ctrl_cls }).unwrap();
    assert_eq!(x2.hit_by(10.0, 100.0, Some(lazy_ctrl), None).unwrap(), 0.0);
}

/// Pre-Sol hardening (PR #962):
/// 1. Unloaded non-consumer victim returns `Ok(None)` without residency refusal (ancestry before residency).
/// 2. Direct and inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) on `bTrackDamage` refuse
///    write-free with typed `NotRead` in `plan_cap` (while a clean child override succeeds).
#[test]
fn pre_sol_hardening_ancestry_order_and_skipped_tags() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_core::{ObjectPath, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    // 1. Unloaded non-consumer victim checks ancestry before residency.
    let mut x = fx();
    let actor_cls = x.class("Engine.Actor");
    let lazy_actor = x.vm.space.alloc_stand_in(actor_cls, "LazyActor", Origin::Default { class: actor_cls }).unwrap();
    assert!(plan_cap(&x.vm, lazy_actor, x.region, None, None, 10.0, 100.0, 100.0).unwrap().is_none());

    // 2. Direct and inherited skipped-decode tags on bTrackDamage -> NotRead write-free.
    static SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_hit_region_skip_{}_{}",
        std::process::id(),
        SKIP_N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let core_pkg = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let wg_pkg = {
        let mut d = Declarations::new(&["Bool"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let reg_cls = d.cls("HitRegionDefinition", obj_imp);
        d.prop("Bool", reg_cls, "bTrackDamage", 0);
        d.default_object(reg_cls, "HitRegionDefinition");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Type mismatch (`IntProperty` for declared `BoolProperty`) causes DefStore to skip bTrackDamage.
        arch_body.extend(d.p.tag("bTrackDamage", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(reg_cls, "ArchSkippedRegion", arch_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(reg_cls, "ChildInheritedRegion", inh_body);
        inh.archetype = arch_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend(d.p.bool_tag("bTrackDamage", false));
        clean_body.extend_from_slice(&none);
        let mut clean = Export::new(reg_cls, "ChildCleanRegion", clean_body);
        clean.archetype = arch_idx;
        d.p.add_export_with(clean);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), wg_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        std::rc::Rc::new(ow_attr::registry::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.ArchSkippedRegion").unwrap()).unwrap().unwrap();
    let inherited = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.ChildInheritedRegion").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.ChildCleanRegion").unwrap()).unwrap().unwrap();
    let obj_cls = vm.space.classes.by_path("Core.Object").unwrap();
    let victim = vm.space.alloc(obj_cls, "Victim", None, Origin::Runtime).unwrap();

    for (label, reg) in [("direct skipped", direct), ("inherited skipped", inherited)] {
        match plan_cap(&vm, victim, reg, None, None, 10.0, 100.0, 100.0) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("bTrackDamage"), "{label}: {n:?}");
            }
            Err(other) => panic!("{label}: expected NotRead, got {other:?}"),
            Ok(_) => panic!("{label}: expected NotRead, got Ok"),
        }
    }
    assert!(plan_cap(&vm, victim, clean, None, None, 10.0, 100.0, 100.0).unwrap().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}
