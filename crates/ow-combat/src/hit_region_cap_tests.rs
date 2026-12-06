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
        decl(&mut vm, "Role", PropKind::Byte { enum_: None }),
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
    let gore_effect_props = vec![
        decl(&mut vm, "HitRegion", o.clone()),
        decl(&mut vm, "GoreDataIndex", PropKind::Int),
        decl(&mut vm, "HitLocation", PropKind::Struct(vector)),
        decl(&mut vm, "InstigatedBy", o.clone()),
        decl(&mut vm, "Momentum", PropKind::Struct(vector)),
    ];
    let gore_effect_ty = vm
        .space
        .classes
        .define_struct("WillowGame.WillowPawn.ReplicatedGoreEffectData", None, gore_effect_props)
        .unwrap();
    let mut props = consumer_props(&mut vm);
    props.push(decl(&mut vm, "ReplicatedGoreEffect", PropKind::Struct(gore_effect_ty)));
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), props).unwrap();
    let ai_pawn_props = vec![decl(&mut vm, "PlayerMaster", o.clone())];
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), ai_pawn_props).unwrap();
    let props = consumer_props(&mut vm);
    vm.space.classes.define("WillowGame.WillowVehicle", Some(vehicle), props).unwrap();
    let props = consumer_props(&mut vm);
    vm.space.classes.define("WillowGame.WillowInteractiveObject", Some(actor), props).unwrap();

    // Damage types & definitions (invented Test.* damage-source classes for arbitrary inheritance checks, Rule 9).
    let dtd = vm.space.classes.define("WillowGame.DamageTypeDefinition", Some(object), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowDamageTypeDefinition", Some(dtd), vec![]).unwrap();
    let dt_base = vm.space.classes.define("Engine.DamageType", Some(object), vec![]).unwrap();
    let dt_parent = vm.space.classes.define("Test.DmgSource_Parent", Some(dt_base), vec![]).unwrap();
    vm.space.classes.define("Test.DmgSource_Child", Some(dt_parent), vec![]).unwrap();
    vm.space.classes.define("Test.DmgSource_Other", Some(dt_base), vec![]).unwrap();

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
        decl(&mut vm, "bCensored", PropKind::Bool),
        decl(&mut vm, "DamageSpecialMove", o.clone()),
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
        cap_with(&mut self.vm, victim, region, instigator, t, dt, loc, None, d, health, max)
    }
    #[allow(clippy::too_many_arguments)]
    fn hit_full_mom(
        &mut self,
        victim: ObjRef,
        d: f32,
        health: f32,
        max: f32,
        instigator: Option<ObjRef>,
        t: Option<ObjRef>,
        dt: Option<ClassId>,
        loc: Option<[f32; 3]>,
        mom: Option<[f32; 3]>,
    ) -> Result<f32, VmError> {
        let region = self.region;
        cap_with(&mut self.vm, victim, region, instigator, t, dt, loc, mom, d, health, max)
    }
    fn reaction_entry(&self, trigger: f32, threshold: bool, only_death: bool, triggers: Vec<Value>) -> Value {
        let mut v = self.vm.space.classes.default_value(&PropKind::Struct(self.reaction)).unwrap();
        with_field(&self.vm, &mut v, "PercentOfHealthTrigger", Value::Float(trigger)).unwrap();
        with_field(&self.vm, &mut v, "bDamageThreshold", Value::Bool(threshold)).unwrap();
        with_field(&self.vm, &mut v, "bOnlyTriggeredOnOwnerDeath", Value::Bool(only_death)).unwrap();
        with_field(&self.vm, &mut v, "DamageTriggers", Value::array(triggers)).unwrap();
        v
    }
    fn last_reaction_pcts(&self, helper: ObjRef) -> Vec<f32> {
        let Value::Array(list) = self.get(helper, "HitRegionDamageList") else { panic!() };
        let e = list.first().expect("expected hit region record");
        let Value::Array(arr) = member(&self.vm, e, "LastPctHealthForRunDamageTriggeredBehaviors", "t").unwrap().0
        else {
            panic!()
        };
        arr.iter()
            .map(|v| match v {
                Value::Float(f) => *f,
                other => panic!("expected float, got {other:?}"),
            })
            .collect()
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
    let dt_parent = x.class("Test.DmgSource_Parent");
    let dt_other = x.class("Test.DmgSource_Other");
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
    x.set(ev, "DamageTypes", Value::array(vec![Value::Class(Some(dt_parent))]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, None, Some(dt_other), None).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0));
    x.set(ev, "DamageTypes", Value::array(vec![]));
    x.set(ev, "IgnoreDamageTypes", Value::array(vec![Value::Class(Some(dt_other))]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, None, Some(dt_other), None).unwrap(), 10.0);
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

    // Spec §3.3 (Sol r1 finding 3): WITHOUT WorldInfo, crossing threshold (6 + 4 = 10 >= 10 - 0.001) stores 10.0 and
    // completes the hit (CheckActivate does not run without a world).
    assert_eq!(x.hit_by(4.0, 100.0, Some(player_ctrl), None).unwrap(), 4.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(10.0));

    // WITH WorldInfo present on victim, crossing threshold refuses write-free with NotPorted(KISMET)!
    x.set(x.pawn, "WorldInfo", Value::Object(Some(x.world_info)));
    x.set(ev, "CurrentDamage", Value::Float(6.0));
    let before = x.writes();
    assert_eq!(not_ported(x.hit_by(4.0, 100.0, Some(player_ctrl), None)), KISMET);
    assert_eq!(x.writes(), before);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(6.0), "CurrentDamage unchanged on refusal");

    // Repeated reference to the same event in GeneratedEvents accumulates cumulatively (0 + 5 + 5 = 10 >= 10).
    x.set(ev, "CurrentDamage", Value::Float(0.0));
    x.set(x.pawn, "GeneratedEvents", Value::array(vec![Value::Object(Some(ev)), Value::Object(Some(ev))]));
    let before = x.writes();
    assert_eq!(not_ported(x.hit_by(5.0, 100.0, Some(player_ctrl), None)), KISMET);
    assert_eq!(x.writes(), before);
    x.set(x.pawn, "GeneratedEvents", Value::array(vec![Value::Object(Some(ev))]));

    // UsePercentOfMaxHealthLimit on Pawn with WorldInfo present: target = 100 * 0.25 = 25.
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(0.25));
    x.set(ev, "UsePercentOfMaxHealthLimit", Value::Bool(true));
    x.set(ev, "CurrentDamage", Value::Float(0.0));
    x.set(x.helper, "HitRegionDamageList", Value::array(vec![]));
    assert_eq!(x.hit_by(10.0, 100.0, Some(player_ctrl), None).unwrap(), 10.0);
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(10.0));
    let before = x.writes();
    assert_eq!(not_ported(x.hit_by(15.0, 100.0, Some(player_ctrl), None)), KISMET);
    assert_eq!(x.writes(), before);
}

// ---- HR3: DamageTriggers filtering + PlayDamage consumer classification & ReplicateDamageEffect --------------------

#[test]
fn damage_triggers_filter_and_consumer_reaction_classification() {
    let mut x = fx();
    let dtd_a = x.make("WillowGame.WillowDamageTypeDefinition");
    let dtd_b = x.make("WillowGame.WillowDamageTypeDefinition");
    let dt_parent = x.class("Test.DmgSource_Parent");
    let dt_child = x.class("Test.DmgSource_Child");
    let dt_other = x.class("Test.DmgSource_Other");
    let special_move = x.make("Core.Object");

    // 90% trigger does not fire at 10%.
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![x.reaction_entry(0.9, false, false, vec![])]));
    assert_eq!(x.hit(10.0, 100.0).unwrap(), 10.0);
    assert_eq!(x.last_reaction_pcts(x.helper), vec![0.0]);

    // 10% trigger with non-matching DamageTriggers (wrong DamageTypeTrigger, wrong DamageSourceTrigger, or too-high pct) passes!
    let t_wrong_type = x.gore_trigger_entry(0.05, Some(dtd_a), None);
    let t_wrong_src = x.gore_trigger_entry(0.05, None, Some(dt_other));
    let t_high_pct = x.gore_trigger_entry(0.95, None, None);
    let react = x.reaction_entry(0.1, false, false, vec![t_wrong_type, t_wrong_src, t_high_pct]);
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, Some(dtd_b), Some(dt_child), None).unwrap(), 10.0);
    assert_eq!(x.last_reaction_pcts(x.helper), vec![0.0]);

    // Matching DamageTriggers (dt_child is subclass of dt_parent, dtd_a matches, pct <= recent_fraction):
    // 1. Uncensored non-dying WillowPawn with DamageSpecialMove == None & no provider (non-authority Role=0) SUCCEEDS,
    //    updating LastPctHealthForRunDamageTriggeredBehaviors[0] = after without writing ReplicatedGoreEffect!
    let t_match = x.gore_trigger_entry(0.1, Some(dtd_a), Some(dt_parent));
    let react_safe = x.reaction_entry(0.1, false, false, vec![t_match.clone()]);
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react_safe]));
    assert_eq!(x.hit_full(x.pawn, 10.0, 100.0, 100.0, None, Some(dtd_a), Some(dt_child), None).unwrap(), 10.0);
    assert!((x.last_reaction_pcts(x.helper)[0] - 0.3).abs() < 1e-5, "after = 30/100 = 0.3");
    assert_eq!(x.get(x.pawn, "bNetDirty"), Value::Bool(false), "non-authority pawn does not replicate gore");

    // 2. Authority WillowPawn (Role == 3): fires two reactions (indices 0 and 1) on one hit -> sets GoreDataIndex
    //    bits (1 << 1) | (1 << 2) = 6, HitRegion, HitLocation, InstigatedBy, Momentum, bNetDirty = true!
    let auth_pawn = x.make("WillowGame.WillowPawn");
    let auth_helper = x.make("WillowGame.HitRegionHelper");
    let inst = x.make("Engine.PlayerController");
    x.set(auth_pawn, "MyHitRegionHelper", Value::Object(Some(auth_helper)));
    x.set(auth_pawn, "Role", Value::Byte(3));
    let mut r0 = x.reaction_entry(0.1, false, false, vec![t_match.clone()]);
    with_field(&x.vm, &mut r0, "bRepeatableEvent", Value::Bool(true)).unwrap();
    let r1 = x.reaction_entry(0.1, false, false, vec![]);
    let r2 = x.reaction_entry(0.25, false, false, vec![]);
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![r0, r1, r2]));
    assert_eq!(
        x.hit_full_mom(
            auth_pawn,
            15.0,
            100.0,
            100.0,
            Some(inst),
            Some(dtd_a),
            Some(dt_child),
            Some([1.0, 2.0, 3.0]),
            Some([4.0, 5.0, 6.0]),
        )
        .unwrap(),
        15.0
    );
    assert_eq!(x.get(auth_pawn, "bNetDirty"), Value::Bool(true));
    let gore = x.get(auth_pawn, "ReplicatedGoreEffect");
    assert_eq!(member(&x.vm, &gore, "HitRegion", "t").unwrap().0, Value::Object(Some(x.region)));
    assert_eq!(member(&x.vm, &gore, "GoreDataIndex", "t").unwrap().0, Value::Int((1 << 1) | (1 << 2)));
    assert_eq!(member(&x.vm, &gore, "InstigatedBy", "t").unwrap().0, Value::Object(Some(inst)));
    let gloc = member(&x.vm, &gore, "HitLocation", "t").unwrap().0;
    assert_eq!(member(&x.vm, &gloc, "X", "t").unwrap().0, Value::Float(1.0));
    let gmom = member(&x.vm, &gore, "Momentum", "t").unwrap().0;
    assert_eq!(member(&x.vm, &gmom, "Z", "t").unwrap().0, Value::Float(6.0));
    let pcts = x.last_reaction_pcts(auth_helper);
    assert!((pcts[0] - 0.15).abs() < 1e-5 && (pcts[1] - 0.15).abs() < 1e-5 && pcts[2] == 0.0);

    // Same (HitRegion, InstigatedBy, Momentum) and heal bit 0 clear -> next hit adds reaction 2 bit without resetting!
    assert_eq!(
        x.hit_full_mom(
            auth_pawn,
            15.0,
            85.0,
            100.0,
            Some(inst),
            Some(dtd_a),
            Some(dt_child),
            Some([7.0, 8.0, 9.0]),
            Some([4.0, 5.0, 6.0]),
        )
        .unwrap(),
        15.0
    );
    let gore = x.get(auth_pawn, "ReplicatedGoreEffect");
    assert_eq!(member(&x.vm, &gore, "GoreDataIndex", "t").unwrap().0, Value::Int((1 << 1) | (1 << 2) | (1 << 3)));

    // Different Momentum resets GoreDataIndex before setting bit 1 << 1 (only repeatable r0 fires again).
    assert_eq!(
        x.hit_full_mom(
            auth_pawn,
            5.0,
            70.0,
            100.0,
            Some(inst),
            Some(dtd_a),
            Some(dt_child),
            Some([0.0, 0.0, 0.0]),
            Some([9.0, 0.0, 0.0]),
        )
        .unwrap(),
        5.0
    );
    let gore = x.get(auth_pawn, "ReplicatedGoreEffect");
    assert_eq!(member(&x.vm, &gore, "GoreDataIndex", "t").unwrap().0, Value::Int(1 << 1));

    // 3. WillowVehicle uncensored reaction with empty provider SUCCEEDS EVEN WHEN DamageSpecialMove is set (spec §3.4)!
    let veh = x.make("WillowGame.WillowVehicle");
    let veh_helper = x.make("WillowGame.HitRegionHelper");
    x.set(veh, "MyHitRegionHelper", Value::Object(Some(veh_helper)));
    let empty_prov = x.make("GearboxFramework.BehaviorProviderDefinition");
    x.set(x.region, "BehaviorProviderDefinition", Value::Object(Some(empty_prov)));
    let mut react_sm = x.reaction_entry(0.1, false, false, vec![t_match.clone()]);
    with_field(&x.vm, &mut react_sm, "DamageSpecialMove", Value::Object(Some(special_move))).unwrap();
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react_sm.clone()]));
    assert_eq!(x.hit_full(veh, 20.0, 100.0, 100.0, None, Some(dtd_a), Some(dt_child), None).unwrap(), 20.0);
    assert!((x.last_reaction_pcts(veh_helper)[0] - 0.2).abs() < 1e-5, "vehicle records reaction health fraction");

    // 4. WillowPawn with non-null DamageSpecialMove refuses NotPorted write-free.
    let sm_pawn = x.make("WillowGame.WillowPawn");
    let sm_helper = x.make("WillowGame.HitRegionHelper");
    x.set(sm_pawn, "MyHitRegionHelper", Value::Object(Some(sm_helper)));
    let before = x.writes();
    assert!(not_ported(x.hit_full(sm_pawn, 10.0, 100.0, 100.0, None, Some(dtd_a), Some(dt_child), None)).starts_with(BEHAVIORS));
    assert_eq!(x.writes(), before);

    // 5. bCensored == true refuses NotPorted write-free (even on WillowVehicle!).
    let mut react_censored = x.reaction_entry(0.1, false, false, vec![]);
    with_field(&x.vm, &mut react_censored, "bCensored", Value::Bool(true)).unwrap();
    with_field(&x.vm, &mut react_censored, "bRepeatableEvent", Value::Bool(true)).unwrap();
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react_censored]));
    let before = x.writes();
    assert!(not_ported(x.hit_full(veh, 10.0, 100.0, 100.0, None, None, None, None)).starts_with(BEHAVIORS));
    assert_eq!(x.writes(), before);

    // 6. WillowInteractiveObject with uncensored reaction and DamageSpecialMove == None STILL refuses NotPorted!
    let io = x.make("WillowGame.WillowInteractiveObject");
    let io_helper = x.make("WillowGame.HitRegionHelper");
    x.set(io, "MyHitRegionHelper", Value::Object(Some(io_helper)));
    x.set(io, "bIsWillowInteractiveObject", Value::Bool(true));
    let mut react_plain = x.reaction_entry(0.1, false, false, vec![]);
    with_field(&x.vm, &mut react_plain, "bRepeatableEvent", Value::Bool(true)).unwrap();
    x.set(x.region, "DamageTriggeredReactions", Value::array(vec![react_plain]));
    let before = x.writes();
    assert!(not_ported(x.hit_full(io, 20.0, 100.0, 100.0, None, None, None, None)).starts_with(BEHAVIORS));
    assert_eq!(x.writes(), before);

    // 7. Non-empty BehaviorSequences refuses NotPorted write-free (even on WillowVehicle!).
    let seq = x.make("Core.Object");
    x.set(empty_prov, "BehaviorSequences", Value::array(vec![Value::Object(Some(seq))]));
    let before = x.writes();
    assert!(not_ported(x.hit_full(veh, 10.0, 100.0, 100.0, None, None, None, None)).starts_with(BEHAVIORS));
    assert_eq!(x.writes(), before);
    x.set(empty_prov, "BehaviorSequences", Value::array(vec![]));

    // 8. bOnlyTriggeredOnOwnerDeath ignores bDamageThreshold (fires even though before == 0.3 >= trigger 0.1) only on
    //    death; dying WillowPawn refuses NotPorted (death-animation fallback) write-free!
    let mut react_death = x.reaction_entry(0.1, true, true, vec![]);
    with_field(&x.vm, &mut react_death, "bRepeatableEvent", Value::Bool(true)).unwrap();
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

// ---- HR6: Exhaustive 12-class Controller damage-number dispatch (write-free NotPorted for WPC / mastered mind) -----

#[test]
fn independent_region_twelve_class_controller_dispatch_and_wpc_not_ported_boundary() {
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

    // Spec §3.6 (Sol r1 finding 4): EVEN WITH WorldInfo and RecentDamageEvents[6] wired, WillowPlayerController,
    // WillowPendingLevelPlayerController, and mastered WillowMind MUST stop write-free with NotPorted(DAMAGE_NUMBERS)
    // until target display eligibility and multi-match slot selection are established.
    let wpc = x.make("WillowGame.WillowPlayerController");
    x.set(wpc, "WorldInfo", Value::Object(Some(x.world_info)));
    x.set(x.world_info, "TimeSeconds", Value::Float(10.0));
    let owner_loc = x.vec3([11.0, 22.0, 33.0]);
    x.set(x.pawn, "Location", owner_loc);
    let wdtd = x.make("WillowGame.WillowDamageTypeDefinition");

    let before = x.writes();
    assert_eq!(
        not_ported(x.hit_full(x.pawn, 7.0, 100.0, 100.0, Some(wpc), Some(wdtd), None, Some([1.0, 2.0, 3.0]))),
        DAMAGE_NUMBERS
    );
    assert_eq!(x.writes(), before, "WPC refusal must be write-free");
    assert_eq!(x.get(wpc, "CurrentPlayerRecentDamageEventIndex"), Value::Int(0));
    assert_eq!(x.get(wpc, "bNetDirty"), Value::Bool(false));

    // Mastered WillowMind forwarding to WPC refuses write-free with NotPorted(DAMAGE_NUMBERS).
    x.set(ai_pawn, "PlayerMaster", Value::Object(Some(wpc)));
    let before = x.writes();
    assert_eq!(
        not_ported(x.hit_full(x.pawn, 3.0, 100.0, 100.0, Some(mind), Some(wdtd), None, Some([1.0, 2.0, 3.0]))),
        DAMAGE_NUMBERS
    );
    assert_eq!(x.writes(), before, "mastered WillowMind refusal must be write-free");

    // WillowPendingLevelPlayerController (subclass of WPC) refuses write-free with NotPorted(DAMAGE_NUMBERS).
    let pending = x.make("WillowGame.WillowPendingLevelPlayerController");
    x.set(pending, "WorldInfo", Value::Object(Some(x.world_info)));
    let before = x.writes();
    assert_eq!(
        not_ported(x.hit_full(x.pawn, 2.0, 100.0, 100.0, Some(pending), Some(wdtd), None, Some([1.0, 2.0, 3.0]))),
        DAMAGE_NUMBERS
    );
    assert_eq!(x.writes(), before, "pending WPC refusal must be write-free");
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

/// Sol `high` r1 finding 2: `AdjustDamage` replans stage 13 against post-callback state after `commit_shield` runs
/// synchronous shield callbacks (`ShieldPrimedStateChanged`). A nested hit landed inside the shield callback must NOT
/// be overwritten by stale pre-callback `CurrentDamage` / `HitRegionDamageList`, and if the nested hit pushes the
/// cumulative Kismet total across `DamageThreshold` with `WorldInfo` present, the outer commit refuses with
/// `NotPorted(KISMET)` (prefixed `"stopped after partial writes: "`) rather than missing the threshold.
#[test]
fn adjust_damage_replans_stage13_after_shield_callback_nested_hit() {
    use std::cell::Cell;
    use ow_core::ObjectPath;
    use ow_vm::api::FunctionDecl;

    let mut x = fx();
    let object = x.class("Core.Object");
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };

    // Extend VM with minimal pipeline, shield pool, body class, and trace structs needed by AdjustDamage.
    let mut sum_props = Vec::new();
    for f in [
        "InitialDamage",
        "PreviousHealth",
        "AIDamageScaleReduction",
        "ExpLevelDifferenceReduction",
        "DamageSourceReduction",
        "InstigatorDamageTypeReduction",
        "HitRegionReduction",
        "ShieldReduction",
        "DamageDealtToShields",
        "DamageSeverityPercent",
        "IntrinsicArmorReduction",
        "DamageSurfaceReduction",
        "HitRegionCapReduction",
        "ProtectionTimerReduction",
        "FinalDamage",
    ] {
        sum_props.push(decl(&mut x.vm, f, PropKind::Float));
    }
    for b in ["bWasMaxHealth", "bWasInjured", "bWasCrit"] {
        sum_props.push(decl(&mut x.vm, b, PropKind::Bool));
    }
    sum_props.push(decl(&mut x.vm, "HitRegion", o.clone()));
    sum_props.push(decl_arr(&mut x.vm, "DamageTakenSkillEventsTriggered", byte.clone(), 8));
    sum_props.push(decl_arr(&mut x.vm, "DamageDealtSkillEventsTriggered", byte.clone(), 8));
    let summary_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.WillowDamagePipeline.DamageEventSummary", None, sum_props)
        .unwrap();

    let pool_ref_props = vec![
        decl(&mut x.vm, "PoolIndexInManager", byte.clone()),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "PoolManager", o.clone()),
        decl(&mut x.vm, "Data", o.clone()),
    ];
    let pool_ref_ty = x
        .vm
        .space
        .classes
        .define_struct("Engine.ResourcePoolManager.ResourcePoolReference", None, pool_ref_props)
        .unwrap();

    let pool_props = vec![
        decl(&mut x.vm, "CurrentValue", PropKind::Float),
        decl(&mut x.vm, "MinValue", PropKind::Float),
        decl(&mut x.vm, "MaxValue", PropKind::Float),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "bIsAuthoritative", PropKind::Bool),
        decl(&mut x.vm, "PoolIdleDelayStartTime", PropKind::Float),
        decl(&mut x.vm, "RateRemainder", PropKind::Float),
        decl(&mut x.vm, "Definition", o.clone()),
    ];
    let base_pool_cls = x.vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    let shield_pool_props = vec![decl(&mut x.vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool)];
    let pool_cls = x
        .vm
        .space
        .classes
        .define("WillowGame.ShieldResourcePool", Some(base_pool_cls), shield_pool_props)
        .unwrap();
    let mgr_props = vec![decl_arr(&mut x.vm, "ResourcePools", o.clone(), 16)];
    x.vm.space.classes.define("Engine.ResourcePoolManager", Some(object), mgr_props).unwrap();

    let body_props = vec![decl(&mut x.vm, "DefaultHitRegion", o.clone())];
    x.vm.space.classes.define("WillowGame.BodyClassDefinition", Some(object), body_props).unwrap();

    let pipe_props = vec![
        decl(&mut x.vm, "DamageSummary", PropKind::Struct(summary_ty)),
        decl(&mut x.vm, "DamageTypeDef", o.clone()),
        decl(&mut x.vm, "ImpactDefinition", o.clone()),
    ];
    let pipe_cls = x.vm.space.classes.define("WillowGame.WillowDamagePipeline", Some(object), pipe_props).unwrap();

    let wpawn = x.class("WillowGame.WillowPawn");
    let shielded_props = vec![
        decl(&mut x.vm, "HealthVar", PropKind::Float),
        decl(&mut x.vm, "HealthMaxVar", PropKind::Float),
        decl(&mut x.vm, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
        decl(&mut x.vm, "ShieldVar", PropKind::Int),
        decl(&mut x.vm, "IntrinsicArmor", PropKind::Float),
        decl(&mut x.vm, "PlayerAvertDeathChance", PropKind::Float),
        decl(&mut x.vm, "BodyClass", o.clone()),
        decl(&mut x.vm, "bCloaked", byte.clone()),
    ];
    x.vm.space.classes.define("Test.ShieldedHitPawn", Some(wpawn), shielded_props).unwrap();

    // Register AdjustDamage native on WillowDamagePipeline.
    let fn_decl = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
        "WillowGame.WillowDamagePipeline.AdjustDamage",
    )
    .with_params(vec![
        decl(&mut x.vm, "IncomingDamage", PropKind::Float),
        decl(&mut x.vm, "DamageSeverityPercent", PropKind::Float),
        decl(&mut x.vm, "DamagedActor", o.clone()),
        decl(&mut x.vm, "DamageInstigator", o.clone()),
        decl(&mut x.vm, "HitLocation", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "DamageSource", PropKind::Class { meta: object }),
        decl(&mut x.vm, "HitMomentum", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "HitInfo", PropKind::Int),
    ]);
    let fn_adj = x.vm.declare_function(fn_decl).unwrap();
    x.vm.declare_method(pipe_cls, "AdjustDamage", None, fn_adj).unwrap();
    x.vm.register_native("WillowGame.WillowDamagePipeline.AdjustDamage", Rc::new(crate::damage::adjust_damage)).unwrap();

    // Minimal combat state service required by AdjustDamage (`note`).
    x.vm.add_service(crate::hit::CombatState::default()).unwrap();

    let victim = x.make("Test.ShieldedHitPawn");
    let helper = x.make("WillowGame.HitRegionHelper");
    let body = x.make("WillowGame.BodyClassDefinition");
    let pipe = x.make("WillowGame.WillowDamagePipeline");
    let mgr = x.make("Engine.ResourcePoolManager");
    let pool = x.vm.space.alloc(pool_cls, "ShieldPool", None, Origin::Runtime).unwrap();
    let ev = x.make("WillowGame.SeqEvent_TakeHitRegionDamage");
    x.set(body, "DefaultHitRegion", Value::Object(Some(x.region)));
    x.set(victim, "BodyClass", Value::Object(Some(body)));
    x.set(victim, "MyHitRegionHelper", Value::Object(Some(helper)));
    x.set(victim, "HealthVar", Value::Float(100.0));
    x.set(victim, "HealthMaxVar", Value::Float(100.0));
    x.set(victim, "WorldInfo", Value::Object(Some(x.world_info)));
    x.set(victim, "GeneratedEvents", Value::array(vec![Value::Object(Some(ev))]));
    x.set(ev, "bEnabled", Value::Bool(true));
    x.set(ev, "DamageThreshold", Value::Float(10.0));

    x.set(pool, "MinValue", Value::Float(5.0));
    x.set(pool, "MaxValue", Value::Float(20.0));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    x.set(pool, "PoolGUID", Value::Byte(7));
    x.set(pool, "bIsAuthoritative", Value::Bool(true));
    let mgr_cls = x.vm.space.heap.get(mgr).unwrap().class;
    let p_pools = x.vm.space.prop(mgr_cls, "ResourcePools").unwrap();
    x.vm.space.write(mgr, PropAddr::element(p_pools, 0), Value::Object(Some(pool))).unwrap();
    let mut pool_ref = x.vm.space.classes.default_value(&PropKind::Struct(pool_ref_ty)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolIndexInManager", Value::Byte(0)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolGUID", Value::Byte(7)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolManager", Value::Object(Some(mgr))).unwrap();
    x.set(victim, "ShieldArmor", pool_ref);

    // Install synchronous ShieldPostStampHookOff simulating a ShieldPrimedStateChanged callback landing a nested hit.
    thread_local! {
        static NESTED_TARGET: Cell<Option<(ObjRef, ObjRef, f32)>> = const { Cell::new(None) };
    }
    fn shield_callback(vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
        if let Some((v, r, dmg)) = NESTED_TARGET.with(|c| c.take()) {
            cap(vm, v, r, None, None, dmg, 100.0, 100.0)?;
        }
        Ok(())
    }
    x.vm.add_service(ow_world::pools::ShieldPostStampHookOff(shield_callback)).unwrap();

    let call_adj = |x: &mut Fx, incoming: f32| -> Result<Value, VmError> {
        let zero = x.vec3([0.0, 0.0, 0.0]);
        x.vm.call(
            fn_adj,
            Some(pipe),
            vec![
                Value::Float(incoming),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(None),
                zero.clone(),
                Value::Class(None),
                zero,
                Value::Int(0),
            ],
        )
        .map(|o| o.ret)
    };

    // Case A (no WorldInfo, so Kismet CheckActivate cannot run): Shield (CurrentValue=10, MinValue=5) absorbs 10 and
    // clamps to 5 > 0 (no depletion), leaving carry = 4.0 for stage 13. Callback lands a nested 3.0 hit ->
    // CurrentDamage becomes 3.0; outer replan accumulates 3 + 4 = 7.0 (NOT stale 4.0!) and HitRegionDamageList
    // accumulates 3 + 4 = 7.0!
    x.set(victim, "WorldInfo", Value::Object(None));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    NESTED_TARGET.with(|c| c.set(Some((victim, x.region, 3.0))));
    let res_a = call_adj(&mut x, 14.0);
    assert!(res_a.is_ok(), "Case A AdjustDamage must succeed: {res_a:?}");
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(7.0), "outer hit must not overwrite nested hit's 3.0");
    assert_eq!(x.record_of(helper), Some((7.0, 7.0, false)), "HitRegionDamageList must accumulate both hits");

    // Case B (Sol r2 High #2, spec §3.3): with WorldInfo present and a live SeqEvent_TakeHitRegionDamage listener while
    // commit_shield will run a synchronous ShieldPrimedStateChanged callback, refuse NotPorted(KISMET) BEFORE
    // commit_shield (and before commit_protection) so neither the shield pool nor Kismet CurrentDamage nor
    // HitRegionDamageList is mutated and no RNG is drawn!
    x.set(victim, "WorldInfo", Value::Object(Some(x.world_info)));
    x.set(ev, "CurrentDamage", Value::Float(0.0));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    let draws_before = x.vm.rng.draws();
    NESTED_TARGET.with(|c| c.set(Some((victim, x.region, 6.0))));
    let err_b = call_adj(&mut x, 14.0).unwrap_err();
    match err_b {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert!(n.what.contains(KISMET), "must refuse on live Kismet + shield callback: {n}");
        }
        other => panic!("expected NotPorted(KISMET), got {other:?}"),
    }
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(10.0), "shield pool must NOT be written before KISMET refusal");
    assert!(NESTED_TARGET.with(|c| c.take()).is_some(), "shield callback must NOT have run");
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0), "CurrentDamage must remain 0.0");
    assert_eq!(x.record_of(helper), Some((7.0, 7.0, false)), "HitRegionDamageList must remain untouched");
    assert_eq!(x.vm.rng.draws(), draws_before, "zero RNG draws");

    // Case C (Sol r3 High, outer filter hiding callback-reachable listener): MinDamageAmount = 5, DamageThreshold = 6,
    // WorldInfo present. Outer hit carries 4.0 past the shield (< MinDamageAmount = 5), so the outer hit itself skips
    // the listener, yet the callback's nested hit deals 6.0 (>= DamageThreshold = 6). Must STILL refuse write-free
    // NotPorted(KISMET) BEFORE commit_shield and BEFORE resetting DamageSummary!
    x.set(ev, "MinDamageAmount", Value::Float(5.0));
    x.set(ev, "DamageThreshold", Value::Float(6.0));
    x.set(ev, "CurrentDamage", Value::Float(0.0));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    let mut prev_summary = x.get(pipe, "DamageSummary");
    with_field(&x.vm, &mut prev_summary, "FinalDamage", Value::Float(99.0)).unwrap();
    x.set(pipe, "DamageSummary", prev_summary);
    let draws_before = x.vm.rng.draws();
    NESTED_TARGET.with(|c| c.set(Some((victim, x.region, 6.0))));
    let err_c = call_adj(&mut x, 14.0).unwrap_err();
    match err_c {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert!(n.what.contains(KISMET), "must refuse even when outer hit fails MinDamageAmount: {n}");
        }
        other => panic!("expected NotPorted(KISMET), got {other:?}"),
    }
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(10.0), "shield pool must stay 10.0");
    assert!(NESTED_TARGET.with(|c| c.take()).is_some(), "shield callback must NOT have run");
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0), "CurrentDamage must stay 0.0");
    assert_eq!(x.record_of(helper), Some((7.0, 7.0, false)), "HitRegionDamageList must stay untouched");
    assert_eq!(
        m_float(&x.vm, &x.get(pipe, "DamageSummary"), "FinalDamage").unwrap(),
        99.0,
        "DamageSummary must stay untouched on preflight refusal"
    );
    assert_eq!(x.vm.rng.draws(), draws_before, "zero RNG draws");
}

/// Sol r2 High #1 (`crates/ow-combat/src/damage.rs:906`, `:940`): `AdjustDamage` commits stages in native order
/// `10 (shield) -> 13 (hit_region_cap) -> 15 (protection timer)`. When BOTH `shield_plan` and `prot_plan` are present
/// and `ShieldPrimedStateChanged` lands a nested hit reducing the remaining region cap from 15 to 5:
/// 1. Stage 15 does NOT commit prematurely before stage 13 (inactive timer that would arm at 15 stays inactive at 5
///    with 0 RNG draws, `HitRegionCapReduction == 10.0`, `ProtectionTimerReduction == 0.0`, `FinalDamage == 5.0`).
/// 2. With an active protection timer, stage 15 replans against post-cap `5.0` (NOT stale `15.0`), keeping
///    `HitRegionCapReduction`, `ProtectionTimerReduction`, and `FinalDamage` consistent.
#[test]
fn adjust_damage_post_shield_cap_replan_updates_final_damage_with_protection_timer() {
    use ow_core::ObjectPath;
    use ow_vm::api::FunctionDecl;
    use std::cell::Cell;

    let mut x = fx();
    let object = x.class("Core.Object");
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };

    let mut sum_props = Vec::new();
    for f in [
        "InitialDamage",
        "PreviousHealth",
        "AIDamageScaleReduction",
        "ExpLevelDifferenceReduction",
        "DamageSourceReduction",
        "InstigatorDamageTypeReduction",
        "HitRegionReduction",
        "ShieldReduction",
        "DamageDealtToShields",
        "DamageSeverityPercent",
        "IntrinsicArmorReduction",
        "DamageSurfaceReduction",
        "HitRegionCapReduction",
        "ProtectionTimerReduction",
        "FinalDamage",
    ] {
        sum_props.push(decl(&mut x.vm, f, PropKind::Float));
    }
    for b in ["bWasMaxHealth", "bWasInjured", "bWasCrit"] {
        sum_props.push(decl(&mut x.vm, b, PropKind::Bool));
    }
    sum_props.push(decl(&mut x.vm, "HitRegion", o.clone()));
    sum_props.push(decl_arr(&mut x.vm, "DamageTakenSkillEventsTriggered", byte.clone(), 8));
    sum_props.push(decl_arr(&mut x.vm, "DamageDealtSkillEventsTriggered", byte.clone(), 8));
    let summary_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.WillowDamagePipeline.DamageEventSummary", None, sum_props)
        .unwrap();

    let pool_ref_props = vec![
        decl(&mut x.vm, "PoolIndexInManager", byte.clone()),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "PoolManager", o.clone()),
        decl(&mut x.vm, "Data", o.clone()),
    ];
    let pool_ref_ty = x
        .vm
        .space
        .classes
        .define_struct("Engine.ResourcePoolManager.ResourcePoolReference", None, pool_ref_props)
        .unwrap();

    let init_props = vec![
        decl(&mut x.vm, "BaseValueConstant", PropKind::Float),
        decl(&mut x.vm, "BaseValueScaleConstant", PropKind::Float),
        decl(&mut x.vm, "BaseValueAttribute", o.clone()),
        decl(&mut x.vm, "InitializationDefinition", o.clone()),
    ];
    let init_ty = x
        .vm
        .space
        .classes
        .define_struct("Engine.AttributeInitializationData", None, init_props)
        .unwrap();

    let pool_props = vec![
        decl(&mut x.vm, "CurrentValue", PropKind::Float),
        decl(&mut x.vm, "MinValue", PropKind::Float),
        decl(&mut x.vm, "MaxValue", PropKind::Float),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "bIsAuthoritative", PropKind::Bool),
        decl(&mut x.vm, "PoolIdleDelayStartTime", PropKind::Float),
        decl(&mut x.vm, "RateRemainder", PropKind::Float),
        decl(&mut x.vm, "Definition", o.clone()),
    ];
    let base_pool_cls = x.vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    let shield_pool_props = vec![decl(&mut x.vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool)];
    let pool_cls = x
        .vm
        .space
        .classes
        .define("WillowGame.ShieldResourcePool", Some(base_pool_cls), shield_pool_props)
        .unwrap();
    let mgr_props = vec![decl_arr(&mut x.vm, "ResourcePools", o.clone(), 16)];
    x.vm.space.classes.define("Engine.ResourcePoolManager", Some(object), mgr_props).unwrap();

    let body_props = vec![decl(&mut x.vm, "DefaultHitRegion", o.clone())];
    x.vm.space.classes.define("WillowGame.BodyClassDefinition", Some(object), body_props).unwrap();

    let gdef_props = vec![
        decl(&mut x.vm, "GlobalAIDamageScale", PropKind::Struct(init_ty)),
        decl(&mut x.vm, "AIDamageScaleByLevelDifference", PropKind::Array(Box::new(PropKind::Float))),
        decl(&mut x.vm, "ProtectionTimerThreshold", PropKind::Float),
        decl(&mut x.vm, "ProtectionTimerMaintainedMaxHealthPct", PropKind::Float),
        decl(&mut x.vm, "ProtectionTimerDurationInSeconds", PropKind::Float),
    ];
    x.vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), gdef_props).unwrap();
    let wg_props = vec![decl(&mut x.vm, "TheGlobalsDefinition", o.clone())];
    x.vm.space.classes.define("WillowGame.WillowGlobals", Some(object), wg_props).unwrap();

    let pipe_props = vec![
        decl(&mut x.vm, "DamageSummary", PropKind::Struct(summary_ty)),
        decl(&mut x.vm, "DamageTypeDef", o.clone()),
        decl(&mut x.vm, "ImpactDefinition", o.clone()),
    ];
    let pipe_cls = x.vm.space.classes.define("WillowGame.WillowDamagePipeline", Some(object), pipe_props).unwrap();

    let wpawn = x.class("WillowGame.WillowPawn");
    let iprot = x.vm.space.classes.define("WillowGame.IProtectionTimer", Some(wpawn), vec![]).unwrap();
    let player_props = vec![
        decl(&mut x.vm, "HealthVar", PropKind::Float),
        decl(&mut x.vm, "HealthMaxVar", PropKind::Float),
        decl(&mut x.vm, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
        decl(&mut x.vm, "ShieldVar", PropKind::Int),
        decl(&mut x.vm, "IntrinsicArmor", PropKind::Float),
        decl(&mut x.vm, "PlayerAvertDeathChance", PropKind::Float),
        decl(&mut x.vm, "BodyClass", o.clone()),
        decl(&mut x.vm, "bCloaked", byte.clone()),
        decl(&mut x.vm, "bStatic", PropKind::Bool),
        decl(&mut x.vm, "bIsProtectionTimerActive", PropKind::Bool),
        decl(&mut x.vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
    ];
    let player_cls = x.vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(iprot), player_props).unwrap();

    let fn_decl = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
        "WillowGame.WillowDamagePipeline.AdjustDamage",
    )
    .with_params(vec![
        decl(&mut x.vm, "IncomingDamage", PropKind::Float),
        decl(&mut x.vm, "DamageSeverityPercent", PropKind::Float),
        decl(&mut x.vm, "DamagedActor", o.clone()),
        decl(&mut x.vm, "DamageInstigator", o.clone()),
        decl(&mut x.vm, "HitLocation", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "DamageSource", PropKind::Class { meta: object }),
        decl(&mut x.vm, "HitMomentum", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "HitInfo", PropKind::Int),
    ]);
    let fn_adj = x.vm.declare_function(fn_decl).unwrap();
    x.vm.declare_method(pipe_cls, "AdjustDamage", None, fn_adj).unwrap();
    x.vm.register_native("WillowGame.WillowDamagePipeline.AdjustDamage", Rc::new(crate::damage::adjust_damage)).unwrap();

    let gdef = x.make("WillowGame.GlobalsDefinition");
    let mut scale_one = x.vm.space.classes.default_value(&PropKind::Struct(init_ty)).unwrap();
    with_field(&x.vm, &mut scale_one, "BaseValueConstant", Value::Float(1.0)).unwrap();
    with_field(&x.vm, &mut scale_one, "BaseValueScaleConstant", Value::Float(1.0)).unwrap();
    x.set(gdef, "GlobalAIDamageScale", scale_one);
    x.set(gdef, "ProtectionTimerThreshold", Value::Float(0.5));
    x.set(gdef, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.1));
    x.set(gdef, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
    let globals = x.make("WillowGame.WillowGlobals");
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));
    let q = ow_world::query::install(&mut x.vm).unwrap();
    q.borrow_mut().set_globals(globals);
    x.vm.add_service(ow_world::timers::Timers::new()).unwrap();
    let mut combat = crate::hit::CombatState::default();
    combat.globals = Some(gdef);
    x.vm.add_service(combat).unwrap();

    let ctrl_base = x.class("Engine.Controller");
    let ai_ctrl_props = vec![decl(&mut x.vm, "Pawn", o.clone())];
    let ai_ctrl_cls = x
        .vm
        .space
        .classes
        .define("Test.AIInstigatorController", Some(ctrl_base), ai_ctrl_props)
        .unwrap();
    let victim = x.vm.space.alloc(player_cls, "ProtectedPlayer", None, Origin::Runtime).unwrap();
    let ai_instigator = x.vm.space.alloc(ai_ctrl_cls, "AIInstigator", None, Origin::Runtime).unwrap();
    x.set(ai_instigator, "bIsPlayer", Value::Bool(false));
    let helper = x.make("WillowGame.HitRegionHelper");
    let body = x.make("WillowGame.BodyClassDefinition");
    let pipe = x.make("WillowGame.WillowDamagePipeline");
    let mgr = x.make("Engine.ResourcePoolManager");
    let pool = x.vm.space.alloc(pool_cls, "ShieldPool", None, Origin::Runtime).unwrap();

    // Region share M = 100 * 0.25 = 25.0.
    x.set(x.region, "PercentOfMaxHealthLimit", Value::Float(0.25));
    x.set(body, "DefaultHitRegion", Value::Object(Some(x.region)));
    x.set(victim, "BodyClass", Value::Object(Some(body)));
    x.set(victim, "MyHitRegionHelper", Value::Object(Some(helper)));
    x.set(victim, "HealthMaxVar", Value::Float(100.0));
    x.set(pool, "MinValue", Value::Float(5.0));
    x.set(pool, "MaxValue", Value::Float(20.0));
    x.set(pool, "PoolGUID", Value::Byte(7));
    x.set(pool, "bIsAuthoritative", Value::Bool(true));
    let mgr_cls = x.vm.space.heap.get(mgr).unwrap().class;
    let p_pools = x.vm.space.prop(mgr_cls, "ResourcePools").unwrap();
    x.vm.space.write(mgr, PropAddr::element(p_pools, 0), Value::Object(Some(pool))).unwrap();
    let mut pool_ref = x.vm.space.classes.default_value(&PropKind::Struct(pool_ref_ty)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolIndexInManager", Value::Byte(0)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolGUID", Value::Byte(7)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolManager", Value::Object(Some(mgr))).unwrap();
    x.set(victim, "ShieldArmor", pool_ref);

    thread_local! {
        static PROT_NESTED_TARGET: Cell<Option<(ObjRef, ObjRef, f32)>> = const { Cell::new(None) };
    }
    fn prot_shield_callback(vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
        if let Some((v, r, dmg)) = PROT_NESTED_TARGET.with(|c| c.take()) {
            cap(vm, v, r, None, None, dmg, 100.0, 100.0)?;
        }
        Ok(())
    }
    x.vm.add_service(ow_world::pools::ShieldPostStampHookOff(prot_shield_callback)).unwrap();

    let reset_region_to_10 = |x: &mut Fx| {
        x.set(helper, "HitRegionDamageList", Value::array(vec![]));
        assert_eq!(cap(&mut x.vm, victim, x.region, None, None, 10.0, 100.0, 100.0).unwrap(), 10.0);
    };
    let call_adj = |x: &mut Fx, incoming: f32| -> Value {
        let zero = x.vec3([0.0, 0.0, 0.0]);
        x.vm.call(
            fn_adj,
            Some(pipe),
            vec![
                Value::Float(incoming),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(Some(ai_instigator)),
                zero.clone(),
                Value::Class(None),
                zero,
                Value::Int(0),
            ],
        )
        .unwrap()
        .ret
    };

    // Sub-case 1: Inactive protection timer that WOULD arm on 15.0 (Health=55, cutoff=50 -> 55 - 15 = 40 < 50),
    // but nested 10.0 hit reduces remaining region cap from 15.0 to 5.0 (55 - 5 = 50 >= 50 -> does NOT arm!).
    reset_region_to_10(&mut x);
    x.set(victim, "HealthVar", Value::Float(55.0));
    x.set(victim, "bIsProtectionTimerActive", Value::Bool(false));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    let draws_before = x.vm.rng.draws();
    PROT_NESTED_TARGET.with(|c| c.set(Some((victim, x.region, 10.0))));
    let summary1 = call_adj(&mut x, 25.0);
    assert_eq!(m_float(&x.vm, &summary1, "HitRegionCapReduction").unwrap(), 10.0);
    assert_eq!(m_float(&x.vm, &summary1, "ProtectionTimerReduction").unwrap(), 0.0);
    assert_eq!(m_float(&x.vm, &summary1, "FinalDamage").unwrap(), 5.0, "FinalDamage must reflect post-callback cap 5.0");
    assert_eq!(x.get(victim, "bIsProtectionTimerActive"), Value::Bool(false), "timer must NOT arm prematurely at 15.0");
    assert_eq!(x.vm.rng.draws(), draws_before, "zero RNG draws when post-cap damage stays above threshold");
    assert_eq!(x.record_of(helper), Some((25.0, 25.0, true)));

    // Sub-case 2: Active protection timer (floor=50, Health=60 -> no clamp at 5.0) with nested hit reducing 15 -> 5:
    // prot_plan is Some, yet FinalDamage must be 5.0 (not stale 15.0!).
    reset_region_to_10(&mut x);
    x.set(victim, "HealthVar", Value::Float(60.0));
    x.set(victim, "bIsProtectionTimerActive", Value::Bool(true));
    x.set(victim, "MinimumHealthMaintainedByProtectionTimer", Value::Float(50.0));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    PROT_NESTED_TARGET.with(|c| c.set(Some((victim, x.region, 10.0))));
    let summary2 = call_adj(&mut x, 25.0);
    assert_eq!(m_float(&x.vm, &summary2, "HitRegionCapReduction").unwrap(), 10.0);
    assert_eq!(m_float(&x.vm, &summary2, "ProtectionTimerReduction").unwrap(), 0.0);
    assert_eq!(m_float(&x.vm, &summary2, "FinalDamage").unwrap(), 5.0, "active prot_plan must not keep stale 15.0");

    // Sub-case 3: Active protection timer (floor=50, Health=53 -> clamps post-cap 5.0 down to 3.0):
    // HitRegionCapReduction == 10.0, ProtectionTimerReduction == 2.0, FinalDamage == 3.0.
    reset_region_to_10(&mut x);
    x.set(victim, "HealthVar", Value::Float(53.0));
    x.set(victim, "bIsProtectionTimerActive", Value::Bool(true));
    x.set(victim, "MinimumHealthMaintainedByProtectionTimer", Value::Float(50.0));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    PROT_NESTED_TARGET.with(|c| c.set(Some((victim, x.region, 10.0))));
    let summary3 = call_adj(&mut x, 25.0);
    assert_eq!(m_float(&x.vm, &summary3, "HitRegionCapReduction").unwrap(), 10.0);
    assert_eq!(m_float(&x.vm, &summary3, "ProtectionTimerReduction").unwrap(), 2.0);
    assert_eq!(m_float(&x.vm, &summary3, "FinalDamage").unwrap(), 3.0);
}

/// Sol r3 Medium (`crates/ow-combat/src/shield_stage.rs`): with the stock `ShieldPostStampHookOff` hook when no
/// `bPrimed` transition will happen, `AdjustDamage` must NOT refuse a sub-threshold hit on a victim with an enabled
/// `SeqEvent_TakeHitRegionDamage` listener and `WorldInfo` present.
#[test]
fn adjust_damage_stock_shield_hook_without_primed_transition_allows_subthreshold_kismet() {
    use ow_core::ObjectPath;
    use ow_vm::api::FunctionDecl;

    let mut x = fx();
    let object = x.class("Core.Object");
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };

    let mut sum_props = Vec::new();
    for f in [
        "InitialDamage",
        "PreviousHealth",
        "AIDamageScaleReduction",
        "ExpLevelDifferenceReduction",
        "DamageSourceReduction",
        "InstigatorDamageTypeReduction",
        "HitRegionReduction",
        "ShieldReduction",
        "DamageDealtToShields",
        "DamageSeverityPercent",
        "IntrinsicArmorReduction",
        "DamageSurfaceReduction",
        "HitRegionCapReduction",
        "ProtectionTimerReduction",
        "FinalDamage",
    ] {
        sum_props.push(decl(&mut x.vm, f, PropKind::Float));
    }
    for f in ["bWasMaxHealth", "bWasInjured", "bWasCrit"] {
        sum_props.push(decl(&mut x.vm, f, PropKind::Bool));
    }
    sum_props.push(decl(&mut x.vm, "HitRegion", o.clone()));
    sum_props.push(decl_arr(&mut x.vm, "DamageTakenSkillEventsTriggered", byte.clone(), 8));
    sum_props.push(decl_arr(&mut x.vm, "DamageDealtSkillEventsTriggered", byte.clone(), 8));
    let summary_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.WillowDamagePipeline.DamageEventSummary", None, sum_props)
        .unwrap();

    let pool_ref_props = vec![
        decl(&mut x.vm, "PoolIndexInManager", byte.clone()),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "PoolManager", o.clone()),
        decl(&mut x.vm, "Data", o.clone()),
    ];
    let pool_ref_ty = x
        .vm
        .space
        .classes
        .define_struct("Engine.ResourcePoolManager.ResourcePoolReference", None, pool_ref_props)
        .unwrap();

    let pool_props = vec![
        decl(&mut x.vm, "CurrentValue", PropKind::Float),
        decl(&mut x.vm, "MinValue", PropKind::Float),
        decl(&mut x.vm, "MaxValue", PropKind::Float),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "bIsAuthoritative", PropKind::Bool),
        decl(&mut x.vm, "PoolIdleDelayStartTime", PropKind::Float),
        decl(&mut x.vm, "RateRemainder", PropKind::Float),
        decl(&mut x.vm, "Definition", o.clone()),
    ];
    let base_pool_cls = x.vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    let shield_pool_props = vec![decl(&mut x.vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool)];
    let pool_cls = x
        .vm
        .space
        .classes
        .define("WillowGame.ShieldResourcePool", Some(base_pool_cls), shield_pool_props)
        .unwrap();
    let mgr_props = vec![decl_arr(&mut x.vm, "ResourcePools", o.clone(), 16)];
    x.vm.space.classes.define("Engine.ResourcePoolManager", Some(object), mgr_props).unwrap();

    let body_props = vec![decl(&mut x.vm, "DefaultHitRegion", o.clone())];
    x.vm.space.classes.define("WillowGame.BodyClassDefinition", Some(object), body_props).unwrap();

    let pipe_props = vec![
        decl(&mut x.vm, "DamageSummary", PropKind::Struct(summary_ty)),
        decl(&mut x.vm, "DamageTypeDef", o.clone()),
        decl(&mut x.vm, "ImpactDefinition", o.clone()),
    ];
    let pipe_cls = x.vm.space.classes.define("WillowGame.WillowDamagePipeline", Some(object), pipe_props).unwrap();

    let wpawn = x.class("WillowGame.WillowPawn");
    let shielded_props = vec![
        decl(&mut x.vm, "HealthVar", PropKind::Float),
        decl(&mut x.vm, "HealthMaxVar", PropKind::Float),
        decl(&mut x.vm, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
        decl(&mut x.vm, "ShieldVar", PropKind::Int),
        decl(&mut x.vm, "IntrinsicArmor", PropKind::Float),
        decl(&mut x.vm, "PlayerAvertDeathChance", PropKind::Float),
        decl(&mut x.vm, "BodyClass", o.clone()),
        decl(&mut x.vm, "bCloaked", byte.clone()),
    ];
    x.vm.space.classes.define("Test.StockShieldKismetPawn", Some(wpawn), shielded_props).unwrap();

    let fn_decl = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
        "WillowGame.WillowDamagePipeline.AdjustDamage",
    )
    .with_params(vec![
        decl(&mut x.vm, "IncomingDamage", PropKind::Float),
        decl(&mut x.vm, "DamageSeverityPercent", PropKind::Float),
        decl(&mut x.vm, "DamagedActor", o.clone()),
        decl(&mut x.vm, "DamageInstigator", o.clone()),
        decl(&mut x.vm, "HitLocation", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "DamageSource", PropKind::Class { meta: object }),
        decl(&mut x.vm, "HitMomentum", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "HitInfo", PropKind::Int),
    ]);
    let fn_adj = x.vm.declare_function(fn_decl).unwrap();
    x.vm.declare_method(pipe_cls, "AdjustDamage", None, fn_adj).unwrap();
    x.vm.register_native("WillowGame.WillowDamagePipeline.AdjustDamage", Rc::new(crate::damage::adjust_damage)).unwrap();

    x.vm.add_service(crate::hit::CombatState::default()).unwrap();
    // Register the stock ShieldPostStampHookOff (matching hit::pools::register); with pool.Definition == None,
    // `shield_plan` returns None (no bPrimed transition -> no callback dispatched).
    x.vm.add_service(ow_world::pools::ShieldPostStampHookOff(crate::hit::pools::shield_post_stamp_hook)).unwrap();

    let victim = x.make("Test.StockShieldKismetPawn");
    let helper = x.make("WillowGame.HitRegionHelper");
    let body = x.make("WillowGame.BodyClassDefinition");
    let pipe = x.make("WillowGame.WillowDamagePipeline");
    let mgr = x.make("Engine.ResourcePoolManager");
    let pool = x.vm.space.alloc(pool_cls, "StockShieldPool", None, Origin::Runtime).unwrap();
    let ev = x.make("WillowGame.SeqEvent_TakeHitRegionDamage");
    x.set(body, "DefaultHitRegion", Value::Object(Some(x.region)));
    x.set(victim, "BodyClass", Value::Object(Some(body)));
    x.set(victim, "MyHitRegionHelper", Value::Object(Some(helper)));
    x.set(victim, "HealthVar", Value::Float(100.0));
    x.set(victim, "HealthMaxVar", Value::Float(100.0));
    x.set(victim, "WorldInfo", Value::Object(Some(x.world_info)));
    x.set(victim, "GeneratedEvents", Value::array(vec![Value::Object(Some(ev))]));
    x.set(ev, "bEnabled", Value::Bool(true));
    x.set(ev, "DamageThreshold", Value::Float(10.0));

    x.set(pool, "MinValue", Value::Float(5.0));
    x.set(pool, "MaxValue", Value::Float(20.0));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    x.set(pool, "PoolGUID", Value::Byte(7));
    x.set(pool, "bIsAuthoritative", Value::Bool(true));
    let mgr_cls = x.vm.space.heap.get(mgr).unwrap().class;
    let p_pools = x.vm.space.prop(mgr_cls, "ResourcePools").unwrap();
    x.vm.space.write(mgr, PropAddr::element(p_pools, 0), Value::Object(Some(pool))).unwrap();
    let mut pool_ref = x.vm.space.classes.default_value(&PropKind::Struct(pool_ref_ty)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolIndexInManager", Value::Byte(0)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolGUID", Value::Byte(7)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolManager", Value::Object(Some(mgr))).unwrap();
    x.set(victim, "ShieldArmor", pool_ref);

    let zero = x.vec3([0.0, 0.0, 0.0]);
    let summary = x
        .vm
        .call(
            fn_adj,
            Some(pipe),
            vec![
                Value::Float(14.0),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(None),
                zero.clone(),
                Value::Class(None),
                zero,
                Value::Int(0),
            ],
        )
        .expect("stock hook with no bPrimed transition must NOT refuse sub-threshold Kismet hit")
        .ret;
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(5.0));
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(4.0));
    assert_eq!(x.record_of(helper), Some((4.0, 4.0, false)));
    assert_eq!(m_float(&x.vm, &summary, "FinalDamage").unwrap(), 4.0);
}

/// Sol r4 High (`crates/ow-combat/src/damage.rs:810`, `:899`): if a Stage 11 (`surface_modifier`) attribute resolver
/// flips `shield.bPrimed` between Stage 10 and Stage 15 so the pending stock shield write now transitions `bPrimed`,
/// Stage 15 preflight recomputes `will_dispatch_callback` against live state and refuses `NotPorted(KISMET)` BEFORE
/// resetting `DamageSummary` or calling `commit_shield`.
#[test]
fn adjust_damage_stage11_primed_mutation_refreshes_callback_guard() {
    use ow_attr::api::{AttrError, ContextResolver, EvalCx, ValueResolver};
    use ow_attr::AttributeSystem;
    use ow_core::ObjectPath;
    use ow_vm::api::FunctionDecl;
    use std::cell::Cell;

    struct DummyContextResolver;
    impl ContextResolver for DummyContextResolver {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            resolver: ObjRef,
            _definition: ObjRef,
            _context: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, AttrError> {
            Ok(Some(resolver))
        }
    }

    struct FlipPrimedValueResolver {
        target: Rc<Cell<Option<(ObjRef, PropId)>>>,
    }
    impl ValueResolver for FlipPrimedValueResolver {
        fn value(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _context: ObjRef,
            _previous: f32,
            cx: &mut EvalCx<'_>,
        ) -> Result<f32, AttrError> {
            if let Some((shield, p_primed)) = self.target.get() {
                cx.world
                    .parts()
                    .space
                    .write(shield, PropAddr::scalar(p_primed), Value::Bool(false))
                    .unwrap();
            }
            Ok(1.0)
        }
    }

    let mut x = fx();
    let target = Rc::new(Cell::new(None));
    let attrs = AttributeSystem::new_empty()
        .with_context_resolver("Test.Stage11ContextResolver", DummyContextResolver)
        .unwrap()
        .with_value_resolver(
            "Test.FlipPrimedValueResolver",
            FlipPrimedValueResolver { target: Rc::clone(&target) },
        )
        .unwrap();
    x.vm.attrs = Rc::new(attrs);

    let object = x.class("Core.Object");
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };

    let mut sum_props = Vec::new();
    for f in [
        "InitialDamage",
        "PreviousHealth",
        "AIDamageScaleReduction",
        "ExpLevelDifferenceReduction",
        "DamageSourceReduction",
        "InstigatorDamageTypeReduction",
        "HitRegionReduction",
        "ShieldReduction",
        "DamageDealtToShields",
        "DamageSeverityPercent",
        "IntrinsicArmorReduction",
        "DamageSurfaceReduction",
        "HitRegionCapReduction",
        "ProtectionTimerReduction",
        "FinalDamage",
    ] {
        sum_props.push(decl(&mut x.vm, f, PropKind::Float));
    }
    for f in ["bWasMaxHealth", "bWasInjured", "bWasCrit"] {
        sum_props.push(decl(&mut x.vm, f, PropKind::Bool));
    }
    sum_props.push(decl(&mut x.vm, "HitRegion", o.clone()));
    sum_props.push(decl_arr(&mut x.vm, "DamageTakenSkillEventsTriggered", byte.clone(), 8));
    sum_props.push(decl_arr(&mut x.vm, "DamageDealtSkillEventsTriggered", byte.clone(), 8));
    let summary_ty = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.WillowDamagePipeline.DamageEventSummary", None, sum_props)
        .unwrap();

    let init_props = vec![
        decl(&mut x.vm, "BaseValueConstant", PropKind::Float),
        decl(&mut x.vm, "BaseValueAttribute", o.clone()),
        decl(&mut x.vm, "InitializationDefinition", o.clone()),
        decl(&mut x.vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_ty = x
        .vm
        .space
        .classes
        .define_struct("Engine.AttributeInitializationData", None, init_props)
        .unwrap();

    let attr_props = vec![
        decl(&mut x.vm, "ContextResolverChain", PropKind::Array(Box::new(o.clone()))),
        decl(&mut x.vm, "ValueResolverChain", PropKind::Array(Box::new(o.clone()))),
    ];
    x.vm.space.classes.define("Engine.AttributeDefinition", Some(object), attr_props).unwrap();
    x.vm.space.classes.define("Test.Stage11ContextResolver", Some(object), vec![]).unwrap();
    x.vm.space.classes.define("Test.FlipPrimedValueResolver", Some(object), vec![]).unwrap();

    let dt_props = vec![
        decl(&mut x.vm, "DamageType", byte.clone()),
        decl(&mut x.vm, "bUseStatusEffectInstigatorModifiersForDamage", PropKind::Bool),
        decl(&mut x.vm, "CharacterDamageTypeModifierAttribute", o.clone()),
        decl(&mut x.vm, "FleshDamageModifier", PropKind::Struct(init_ty)),
        decl(&mut x.vm, "bIsHealing", PropKind::Bool),
    ];
    x.vm.space.classes.define("Engine.DamageTypeDefinition", Some(object), dt_props).unwrap();

    let pool_ref_props = vec![
        decl(&mut x.vm, "PoolIndexInManager", byte.clone()),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "PoolManager", o.clone()),
        decl(&mut x.vm, "Data", o.clone()),
    ];
    let pool_ref_ty = x
        .vm
        .space
        .classes
        .define_struct("Engine.ResourcePoolManager.ResourcePoolReference", None, pool_ref_props)
        .unwrap();

    let pool_def_props = vec![decl(&mut x.vm, "Resource", o.clone())];
    x.vm.space.classes.define("Engine.ResourcePoolDefinition", Some(object), pool_def_props).unwrap();

    let pool_props = vec![
        decl(&mut x.vm, "CurrentValue", PropKind::Float),
        decl(&mut x.vm, "MinValue", PropKind::Float),
        decl(&mut x.vm, "MaxValue", PropKind::Float),
        decl(&mut x.vm, "PoolGUID", byte.clone()),
        decl(&mut x.vm, "bIsAuthoritative", PropKind::Bool),
        decl(&mut x.vm, "PoolIdleDelayStartTime", PropKind::Float),
        decl(&mut x.vm, "RateRemainder", PropKind::Float),
        decl(&mut x.vm, "Definition", o.clone()),
        decl(&mut x.vm, "AssociatedProvider", o.clone()),
    ];
    let base_pool_cls = x.vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    let shield_pool_props = vec![decl(&mut x.vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool)];
    let pool_cls = x
        .vm
        .space
        .classes
        .define("WillowGame.ShieldResourcePool", Some(base_pool_cls), shield_pool_props)
        .unwrap();
    let mgr_props = vec![decl_arr(&mut x.vm, "ResourcePools", o.clone(), 16)];
    x.vm.space.classes.define("Engine.ResourcePoolManager", Some(object), mgr_props).unwrap();

    let sdef_props = vec![decl(&mut x.vm, "ShieldPrimeMechanism", byte.clone())];
    x.vm.space.classes.define("WillowGame.ShieldDefinition", Some(object), sdef_props).unwrap();
    let shield_props = vec![
        decl(&mut x.vm, "ShieldDef", o.clone()),
        decl(&mut x.vm, "bPrimed", PropKind::Bool),
    ];
    let shield_cls = x.vm.space.classes.define("WillowGame.WillowShield", Some(object), shield_props).unwrap();

    thread_local! {
        static STAGE11_CALLBACK_RAN: Cell<bool> = const { Cell::new(false) };
    }
    let primed_decl = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowShield.ShieldPrimedStateChanged").unwrap(),
        "WillowGame.WillowShield.ShieldPrimedStateChanged",
    );
    let fn_primed = x.vm.declare_function(primed_decl).unwrap();
    x.vm.declare_method(shield_cls, "ShieldPrimedStateChanged", None, fn_primed).unwrap();
    x.vm.register_native(
        "WillowGame.WillowShield.ShieldPrimedStateChanged",
        Rc::new(|_| {
            STAGE11_CALLBACK_RAN.with(|c| c.set(true));
            Ok(Value::None)
        }),
    )
    .unwrap();

    let body_props = vec![decl(&mut x.vm, "DefaultHitRegion", o.clone())];
    x.vm.space.classes.define("WillowGame.BodyClassDefinition", Some(object), body_props).unwrap();

    let pipe_props = vec![
        decl(&mut x.vm, "DamageSummary", PropKind::Struct(summary_ty)),
        decl(&mut x.vm, "DamageTypeDef", o.clone()),
        decl(&mut x.vm, "ImpactDefinition", o.clone()),
    ];
    let pipe_cls = x.vm.space.classes.define("WillowGame.WillowDamagePipeline", Some(object), pipe_props).unwrap();

    let ctrl_base = x.class("Engine.Controller");
    let ctrl_props = vec![decl(&mut x.vm, "Pawn", o.clone())];
    let ctrl_cls = x.vm.space.classes.define("Test.ShieldOwnerController", Some(ctrl_base), ctrl_props).unwrap();

    let wpawn = x.class("WillowGame.WillowPawn");
    let shielded_props = vec![
        decl(&mut x.vm, "HealthVar", PropKind::Float),
        decl(&mut x.vm, "HealthMaxVar", PropKind::Float),
        decl(&mut x.vm, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
        decl(&mut x.vm, "ShieldVar", PropKind::Int),
        decl(&mut x.vm, "IntrinsicArmor", PropKind::Float),
        decl(&mut x.vm, "PlayerAvertDeathChance", PropKind::Float),
        decl(&mut x.vm, "BodyClass", o.clone()),
        decl(&mut x.vm, "bCloaked", byte.clone()),
        decl(&mut x.vm, "EquippedItems", PropKind::Array(Box::new(o.clone()))),
    ];
    x.vm.space.classes.define("Test.Stage11StaleShieldPawn", Some(wpawn), shielded_props).unwrap();

    let fn_decl = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
        "WillowGame.WillowDamagePipeline.AdjustDamage",
    )
    .with_params(vec![
        decl(&mut x.vm, "IncomingDamage", PropKind::Float),
        decl(&mut x.vm, "DamageSeverityPercent", PropKind::Float),
        decl(&mut x.vm, "DamagedActor", o.clone()),
        decl(&mut x.vm, "DamageInstigator", o.clone()),
        decl(&mut x.vm, "HitLocation", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "DamageSource", PropKind::Class { meta: object }),
        decl(&mut x.vm, "HitMomentum", PropKind::Struct(x.vector)),
        decl(&mut x.vm, "HitInfo", PropKind::Int),
    ]);
    let fn_adj = x.vm.declare_function(fn_decl).unwrap();
    x.vm.declare_method(pipe_cls, "AdjustDamage", None, fn_adj).unwrap();
    x.vm.register_native("WillowGame.WillowDamagePipeline.AdjustDamage", Rc::new(crate::damage::adjust_damage)).unwrap();

    x.vm.add_service(crate::hit::CombatState::default()).unwrap();
    x.vm.add_service(ow_world::pools::ShieldPostStampHookOff(crate::hit::pools::shield_post_stamp_hook)).unwrap();

    let victim = x.make("Test.Stage11StaleShieldPawn");
    let ctrl = x.vm.space.alloc(ctrl_cls, "OwnerCtrl", None, Origin::Runtime).unwrap();
    let sdef = x.make("WillowGame.ShieldDefinition");
    let shield = x.vm.space.alloc(shield_cls, "EquippedShield", None, Origin::Runtime).unwrap();
    let pool_def = x.make("Engine.ResourcePoolDefinition");
    let helper = x.make("WillowGame.HitRegionHelper");
    let body = x.make("WillowGame.BodyClassDefinition");
    let pipe = x.make("WillowGame.WillowDamagePipeline");
    let mgr = x.make("Engine.ResourcePoolManager");
    let pool = x.vm.space.alloc(pool_cls, "StockShieldPool", None, Origin::Runtime).unwrap();
    let ev = x.make("WillowGame.SeqEvent_TakeHitRegionDamage");
    let dt = x.make("Engine.DamageTypeDefinition");
    let attr = x.make("Engine.AttributeDefinition");
    let cr = x.make("Test.Stage11ContextResolver");
    let vr = x.make("Test.FlipPrimedValueResolver");

    // Stage 11 FleshDamageModifier invokes FlipPrimedValueResolver, flipping shield.bPrimed true -> false.
    let p_primed = x.vm.space.prop(shield_cls, "bPrimed").unwrap();
    target.set(Some((shield, p_primed)));
    x.set(attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(cr))]));
    x.set(attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(vr))]));
    let mut flesh_init = x.vm.space.classes.default_value(&PropKind::Struct(init_ty)).unwrap();
    with_field(&x.vm, &mut flesh_init, "BaseValueAttribute", Value::Object(Some(attr))).unwrap();
    with_field(&x.vm, &mut flesh_init, "BaseValueScaleConstant", Value::Float(1.0)).unwrap();
    x.set(dt, "FleshDamageModifier", flesh_init);
    x.set(pipe, "DamageTypeDef", Value::Object(Some(dt)));

    // Mechanism 3: primed iff CurrentValue <= MinValue. At Stage 10, stored_current = 5.0 == MinValue (5.0) => now =
    // true, and bPrimed starts true (so Stage 10 sees NO transition!). Stage 11 flips bPrimed -> false, so at Stage 15
    // preflight now (true) != was (false) -> stock hook WILL dispatch ShieldPrimedStateChanged!
    x.set(sdef, "ShieldPrimeMechanism", Value::Byte(3));
    x.set(shield, "ShieldDef", Value::Object(Some(sdef)));
    x.set(shield, "bPrimed", Value::Bool(true));
    x.set(ctrl, "Pawn", Value::Object(Some(victim)));
    x.set(victim, "EquippedItems", Value::array(vec![Value::Object(Some(shield))]));

    let hr_base = x.class("WillowGame.BodyHitRegionDefinition");
    let flesh_hr_props = vec![decl(&mut x.vm, "DefaultDamageSurfaceType", byte.clone())];
    let flesh_hr_cls = x
        .vm
        .space
        .classes
        .define("Test.FleshHitRegionDefinition", Some(hr_base), flesh_hr_props)
        .unwrap();
    let flesh_region = x.vm.space.alloc(flesh_hr_cls, "FleshRegion", None, Origin::Runtime).unwrap();
    x.set(flesh_region, "bTrackDamage", Value::Bool(true));
    x.set(flesh_region, "PercentOfMaxHealthLimit", Value::Float(0.25));
    x.set(flesh_region, "DefaultDamageSurfaceType", Value::Byte(1));

    x.set(body, "DefaultHitRegion", Value::Object(Some(flesh_region)));
    x.set(victim, "BodyClass", Value::Object(Some(body)));
    x.set(victim, "MyHitRegionHelper", Value::Object(Some(helper)));
    x.set(victim, "HealthVar", Value::Float(100.0));
    x.set(victim, "HealthMaxVar", Value::Float(100.0));
    x.set(victim, "WorldInfo", Value::Object(Some(x.world_info)));
    x.set(victim, "GeneratedEvents", Value::array(vec![Value::Object(Some(ev))]));
    x.set(ev, "bEnabled", Value::Bool(true));
    x.set(ev, "DamageThreshold", Value::Float(10.0));

    x.set(pool, "MinValue", Value::Float(5.0));
    x.set(pool, "MaxValue", Value::Float(20.0));
    x.set(pool, "CurrentValue", Value::Float(10.0));
    x.set(pool, "PoolGUID", Value::Byte(7));
    x.set(pool, "bIsAuthoritative", Value::Bool(true));
    x.set(pool, "Definition", Value::Object(Some(pool_def)));
    x.set(pool, "AssociatedProvider", Value::Object(Some(ctrl)));
    let mgr_cls = x.vm.space.heap.get(mgr).unwrap().class;
    let p_pools = x.vm.space.prop(mgr_cls, "ResourcePools").unwrap();
    x.vm.space.write(mgr, PropAddr::element(p_pools, 0), Value::Object(Some(pool))).unwrap();
    let mut pool_ref = x.vm.space.classes.default_value(&PropKind::Struct(pool_ref_ty)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolIndexInManager", Value::Byte(0)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolGUID", Value::Byte(7)).unwrap();
    with_field(&x.vm, &mut pool_ref, "PoolManager", Value::Object(Some(mgr))).unwrap();
    x.set(victim, "ShieldArmor", pool_ref);

    let mut prev_summary = x.get(pipe, "DamageSummary");
    with_field(&x.vm, &mut prev_summary, "FinalDamage", Value::Float(99.0)).unwrap();
    x.set(pipe, "DamageSummary", prev_summary);
    STAGE11_CALLBACK_RAN.with(|c| c.set(false));

    let zero = x.vec3([0.0, 0.0, 0.0]);
    let err = x
        .vm
        .call(
            fn_adj,
            Some(pipe),
            vec![
                Value::Float(14.0),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(None),
                zero.clone(),
                Value::Class(None),
                zero,
                Value::Int(0),
            ],
        )
        .unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert!(n.what.contains(KISMET), "must refuse KISMET after Stage 11 flipped bPrimed: {n}");
        }
        other => panic!("expected NotPorted(KISMET), got {other:?}"),
    }
    assert_eq!(x.get(shield, "bPrimed"), Value::Bool(false), "Stage 11 resolver actually mutated bPrimed");
    assert!(!STAGE11_CALLBACK_RAN.with(|c| c.get()), "ShieldPrimedStateChanged must NOT have run");
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(10.0), "shield pool must NOT be written");
    assert_eq!(x.get(ev, "CurrentDamage"), Value::Float(0.0), "Kismet CurrentDamage must NOT be written");
    assert_eq!(x.record_of(helper), None, "HitRegionDamageList must NOT be written");
    assert_eq!(
        m_float(&x.vm, &x.get(pipe, "DamageSummary"), "FinalDamage").unwrap(),
        99.0,
        "DamageSummary must NOT be reset or overwritten"
    );
}
