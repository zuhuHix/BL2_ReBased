//! Tests of the VM adapter on invented classes and objects (AGENTS.md rule 9), in both parity modes. AI-assisted
//! (Claude Code).
//!
//! The classes are defined straight into the class table at the paths the adapter reads (`Engine.Pawn`,
//! `WillowGame.WillowMind`, the iterator classes, ...), with only the properties it reads; every value is invented.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_combat::hit::access::{get, set};
use ow_core::{DetMap, Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::Export;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{FunctionDecl, NativePack, Vm};

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);

pub(crate) struct ToyHost {
    pub(crate) exposure: DetMap<ObjRef, f32>,
    pub(crate) registry: Vec<ObjRef>,
}

impl Host for ToyHost {
    fn exposure(&mut self, _vm: &mut Vm, _viewer: ObjRef, target: ObjRef) -> Result<f32, VmError> {
        Ok(self.exposure.get(&target).copied().unwrap_or(0.0))
    }
    fn targetables(&mut self, _vm: &mut Vm) -> Result<Vec<ObjRef>, VmError> {
        Ok(self.registry.clone())
    }
    fn can_be_targeted(&mut self, _vm: &mut Vm, _actor: ObjRef) -> Result<bool, VmError> {
        Ok(true)
    }
}

pub(crate) struct Env {
    pub(crate) vm: Vm,
    pub(crate) dir: PathBuf,
    pub(crate) mind: ObjRef,
    pub(crate) component: ObjRef,
    pub(crate) ai: ObjRef,
    pub(crate) player: ObjRef,
    pub(crate) globals: ObjRef,
    pub(crate) aidef: ObjRef,
    pub(crate) targeting: ObjRef,
    pub(crate) vector: StructId,
    pub(crate) controller_class: ClassId,
    pub(crate) tree_node: StructId,
    pub(crate) object: ClassId,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(crate) fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

pub(crate) fn class(vm: &mut Vm, path: &str, base: ClassId, props: &[(&str, PropKind)]) -> ClassId {
    let props = props.iter().map(|(n, k)| decl(vm, n, k.clone())).collect();
    vm.space.classes.define(path, Some(base), props).unwrap()
}

pub(crate) fn make(vm: &mut Vm, c: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
}

pub(crate) fn vec3(env_vector: StructId, v: [f32; 3]) -> Value {
    Value::structure(env_vector, v.iter().map(|x| Value::Float(*x)).collect())
}

/// An invented world: an AI pawn at the origin facing +X with a mind and a component bound to an invented AI and
/// targeting definition (the live iterator weights), and a player 3,000 uu in front, enemies by default opinion.
pub(crate) fn env(mode: ParityMode) -> Env {
    env_with(mode, &[])
}

/// [`env`] with more invented packages in the store.
pub(crate) fn env_with(mode: ParityMode, extra: &[(&str, Vec<u8>)]) -> Env {
    let dir = std::env::temp_dir().join(format!("ow-ai-vm-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    // A toy WillowGame with only the threat enum, in an order unlike the game's (GetThreatLevel answers by name).
    let willowgame = {
        let mut t = ScriptToy::new(&[]);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        let component = t.class("WillowAIComponent", object);
        let values = ["ETL_SeenInThreatRadius", "ETL_NoThreat", "ETL_InThreatRadius", "ETL_Provoked"];
        let mut payload = 0i32.to_le_bytes().to_vec();
        payload.extend_from_slice(&t.none);
        payload.extend(0i32.to_le_bytes());
        payload.extend((values.len() as i32).to_le_bytes());
        for v in values {
            payload.extend(t.p.fname(v, 0));
        }
        let mut e = Export::new(t.import("Enum"), "EThreatLevel", payload);
        e.outer = component;
        t.p.add_export_with(e);
        t.build()
    };
    let mut files: Vec<(String, &[u8])> = vec![("Core.upk".into(), core.as_slice()), ("WillowGame.upk".into(), willowgame.as_slice())];
    for (name, bytes) in extra {
        files.push((format!("{name}.upk"), bytes.as_slice()));
    }
    let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).expect("store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    // Rooted at the toy Core's Object, so a package class (an action) and these classes share one root.
    let core_object = vm.find_class("Core.Object").unwrap();
    let object = vm.space.classes.define("Toy.ToyObject", Some(core_object), vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let (x, y, z) = (decl(&mut vm, "X", PropKind::Float), decl(&mut vm, "Y", PropKind::Float), decl(&mut vm, "Z", PropKind::Float));
    let vector = vm.space.classes.define_struct("Toy.ToyObject.Vector", None, vec![x, y, z]).unwrap();
    let (p, w, r) = (decl(&mut vm, "Pitch", PropKind::Int), decl(&mut vm, "Yaw", PropKind::Int), decl(&mut vm, "Roll", PropKind::Int));
    let rotator = vm.space.classes.define_struct("Toy.ToyObject.Rotator", None, vec![p, w, r]).unwrap();
    let pawn = class(&mut vm, "Engine.Pawn", object, &[
        ("Location", PropKind::Struct(vector)),
        ("Rotation", PropKind::Struct(rotator)),
        ("Controller", o.clone()),
        ("Allegiance", o.clone()),
        ("bCloaked", PropKind::Bool),
        ("bHidden", PropKind::Bool),
        ("NumAICurrentlyTargeting", PropKind::Int),
        ("CylinderComponent", o.clone()),
        ("DrivenVehicle", o.clone()),
        ("Mesh", o.clone()),
    ]);
    let cylinder = class(&mut vm, "Toy.ToyCylinder", object, &[("CollisionRadius", PropKind::Float)]);
    let allegiance = class(&mut vm, "Toy.ToyAllegiance", object, &[
        ("SelfOpinion", PropKind::Byte { enum_: None }),
        ("DefaultOpinion", PropKind::Byte { enum_: None }),
    ]);
    // The installed WillowMind derives from GearboxMind; its QueryInterface answer is `Controller`'s rule, which reads
    // `MyWillowPawn` for a WillowMind (lane IMPL-GEARBOXMIND-QUERYINTERFACE).
    let gearbox_mind = class(&mut vm, "GearboxFramework.GearboxMind", object, &[]);
    let mind_class = class(&mut vm, "WillowGame.WillowMind", gearbox_mind, &[
        ("WorldInfo", o.clone()),
        ("Pawn", o.clone()),
        ("MyWillowPawn", o.clone()),
        ("AIComponent", o.clone()),
        ("SightViewCone", PropKind::Float),
        ("MinAggroTimeToConsiderAwareOfTarget", PropKind::Float),
        ("bProvoked", PropKind::Bool),
        ("ProvokedLocation", PropKind::Struct(vector)),
    ]);
    let component_class = class(&mut vm, "WillowGame.WillowAIComponent", object, &[
        ("UpdateRate", PropKind::Float),
        ("AIDef", o.clone()),
        ("TargetingDef", o.clone()),
        ("CurrentTarget", o.clone()),
        ("ScriptedTarget", o.clone()),
        ("Holds", PropKind::Array(Box::new(o.clone()))),
        ("LastStateUpdateTime", PropKind::Float),
        ("LastTargetUpdateTime", PropKind::Float),
        ("LastAttackedTime", PropKind::Float),
        ("LastHurtTime", PropKind::Float),
        ("LastAttacker", o.clone()),
        ("MyWillowMind", o.clone()),
    ]);
    let controller_class = class(&mut vm, "Engine.Controller", object, &[("Pawn", o.clone())]);
    let range = {
        let (lo, hi) = (decl(&mut vm, "MinVal", PropKind::Float), decl(&mut vm, "MaxVal", PropKind::Float));
        vm.space.classes.define_struct("Toy.ToyObject.ToyRange", None, vec![lo, hi]).unwrap()
    };
    let node_fields: Vec<(&str, PropKind)> = vec![
        ("Type", PropKind::Byte { enum_: None }),
        ("Children", PropKind::Array(Box::new(PropKind::Int))),
        ("Resource", o.clone()),
        ("CanRunIf", o.clone()),
        ("TimedStart", PropKind::Struct(range)),
        ("TimedReset", PropKind::Struct(range)),
        ("TimedFail", PropKind::Struct(range)),
        ("bStopIfCannotRun", PropKind::Bool),
        ("bInterrupt", PropKind::Bool),
        ("Weights", PropKind::Array(Box::new(PropKind::Float))),
        ("LoopCountMax", PropKind::Array(Box::new(PropKind::Int))),
        ("Conditions", PropKind::Array(Box::new(o.clone()))),
        ("Action", PropKind::Object { class: core_object }),
    ];
    let node_fields = node_fields.into_iter().map(|(n, k)| decl(&mut vm, n, k)).collect();
    let tree_node = vm.space.classes.define_struct("Toy.ToyObject.ToyTreeNode", None, node_fields).unwrap();
    let aidef_class = class(&mut vm, "Toy.ToyAIDefinition", object, &[
        ("TargetSearchRadius", PropKind::Float),
        ("NodeList", PropKind::Array(Box::new(PropKind::Struct(tree_node)))),
    ]);
    let targeting_class = class(&mut vm, "Toy.ToyTargetingDefinition", object, &[
        ("bOverrideSearchRadius", PropKind::Bool),
        ("SearchRadius", PropKind::Float),
        ("CanTargetIf", o.clone()),
        ("StopTargetingIf", o.clone()),
        ("CanTargetFriendliesIf", o.clone()),
        ("bCanTargetFriendlies", PropKind::Bool),
        ("Knowledge", PropKind::Array(Box::new(o.clone()))),
        ("Prioritization", PropKind::Array(Box::new(o.clone()))),
    ]);
    let globals_class = class(&mut vm, "Toy.ToyGlobals", object, &[("AICloseThreatRadius", PropKind::Float)]);
    let mut knowledge = Vec::new();
    for path in [
        "WillowGame.WillowTI_CalcThreat",
        "WillowGame.WillowTI_CalcCanFire",
        "WillowGame.WillowTI_CalcExposure",
        "WillowGame.WillowTI_CalcDistances",
    ] {
        let c = class(&mut vm, path, object, &[]);
        knowledge.push(Value::Object(Some(make(&mut vm, c, "ToyKnowledge"))));
    }
    knowledge.push(Value::Object(None));
    let mut prioritization = Vec::new();
    for (path, weight, max) in [
        ("GearboxFramework.TargetIteratorPrioritizeNearbyTarget", 1.0f32, Some(4000.0f32)),
        ("GearboxFramework.TargetIteratorPrioritizeExposedTargets", 1.0, None),
        ("GearboxFramework.TargetIteratorPrioritizePreviousTarget", 0.5, None),
    ] {
        let mut props = vec![("Weight", PropKind::Float)];
        if max.is_some() {
            props.push(("MaxDistance", PropKind::Float));
        }
        let c = class(&mut vm, path, object, &props);
        let it = make(&mut vm, c, "ToyPrioritizer");
        set(&mut vm, it, "Weight", Value::Float(weight)).unwrap();
        if let Some(m) = max {
            set(&mut vm, it, "MaxDistance", Value::Float(m)).unwrap();
        }
        prioritization.push(Value::Object(Some(it)));
    }
    let ai = make(&mut vm, pawn, "ToyBeast_0");
    let player = make(&mut vm, pawn, "ToyPlayer_0");
    let world_info = make(&mut vm, object, "ToyWorldInfo_0");
    let controller = make(&mut vm, object, "ToyController_0");
    let mind = make(&mut vm, mind_class, "ToyMind_0");
    let component = make(&mut vm, component_class, "ToyComponent_0");
    let aidef = make(&mut vm, aidef_class, "ToyAIDef");
    let targeting = make(&mut vm, targeting_class, "ToyTargeting");
    let globals = make(&mut vm, globals_class, "ToyGlobals");
    let cyl = make(&mut vm, cylinder, "ToyCylinder_0");
    let (beasts, players) = (make(&mut vm, allegiance, "ToyBeasts"), make(&mut vm, allegiance, "ToyPlayers"));
    for a in [beasts, players] {
        set(&mut vm, a, "SelfOpinion", Value::Byte(2)).unwrap();
        set(&mut vm, a, "DefaultOpinion", Value::Byte(0)).unwrap();
    }
    let sets: Vec<(ObjRef, &str, Value)> = vec![
        (ai, "Controller", Value::Object(Some(mind))),
        (ai, "Allegiance", Value::Object(Some(beasts))),
        (ai, "CylinderComponent", Value::Object(Some(cyl))),
        (cyl, "CollisionRadius", Value::Float(90.0)),
        (player, "Controller", Value::Object(Some(controller))),
        (player, "Allegiance", Value::Object(Some(players))),
        (player, "Location", vec3(vector, [3000.0, 0.0, 0.0])),
        (mind, "WorldInfo", Value::Object(Some(world_info))),
        (mind, "Pawn", Value::Object(Some(ai))),
        (mind, "AIComponent", Value::Object(Some(component))),
        (mind, "SightViewCone", Value::Float(0.0)),
        (mind, "MinAggroTimeToConsiderAwareOfTarget", Value::Float(0.1)),
        (component, "UpdateRate", Value::Float(0.25)),
        (component, "AIDef", Value::Object(Some(aidef))),
        (component, "TargetingDef", Value::Object(Some(targeting))),
        (aidef, "TargetSearchRadius", Value::Float(4000.0)),
        (targeting, "Knowledge", Value::Array(Rc::new(knowledge))),
        (targeting, "Prioritization", Value::Array(Rc::new(prioritization))),
        (globals, "AICloseThreatRadius", Value::Float(700.0)),
    ];
    for (o, name, v) in sets {
        assert!(set(&mut vm, o, name, v).unwrap(), "{name}");
    }
    Env { vm, dir, mind, component, ai, player, globals, aidef, targeting, vector, controller_class, tree_node, object }
}

pub(crate) fn host(e: &Env, exposure: f32) -> ToyHost {
    let mut map = DetMap::new();
    map.insert(e.player, exposure);
    ToyHost { exposure: map, registry: vec![e.player, e.ai] }
}

/// Advances the VM's world time to `t` and ticks the mind.
pub(crate) fn tick_at(e: &mut Env, h: &mut ToyHost, t: f32) -> TickReport {
    let dt = t - e.vm.clock.time_seconds();
    e.vm.clock.advance(dt);
    tick_mind(&mut e.vm, h, e.mind, e.globals).unwrap()
}

#[test]
fn the_settings_come_from_the_definitions() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let s = settings(&mut e.vm, e.mind, e.globals).unwrap();
        assert_eq!((s.update_rate, s.search_radius, s.close_threat_radius), (0.25, 4000.0, 700.0));
        assert_eq!((s.collision_radius, s.min_aggro_time, s.sight_view_cone), (Some(90.0), 0.1, 0.0));
        assert_eq!((s.seen_time, s.provoked_time), (2.5, 10.0), "not a den definition: the read defaults");
        assert_eq!(s.knowledge.len(), 5);
        assert_eq!(s.knowledge[4], Knowledge::Empty);
        assert_eq!(s.prioritization[2], (Prioritizer::Previous, 0.5));
        // A component whose definitions the AI start did not bind: NotYet.
        set(&mut e.vm, e.component, "AIDef", Value::Object(None)).unwrap();
        let err = settings(&mut e.vm, e.mind, e.globals).unwrap_err();
        assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotRead), "{mode:?}");
        set(&mut e.vm, e.component, "AIDef", Value::Object(Some(e.aidef))).unwrap();
    }
}

/// The sight rule on the VM: the target is picked one update after the exposure, and the script-visible fields are
/// written: the component's target and times, the mind's flag and location, the player's counter.
#[test]
fn a_tick_writes_what_script_reads() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let mut h = host(&e, 1.0);
        assert!(!tick_at(&mut e, &mut h, 0.125).target_update, "{mode:?}: before UpdateRate");
        let first = tick_at(&mut e, &mut h, 0.25);
        assert_eq!(first.added, vec![e.player], "the AI's own pawn is not a target");
        assert_eq!(get(&mut e.vm, e.component, "CurrentTarget").unwrap(), Some(Value::Object(None)));
        tick_at(&mut e, &mut h, 0.5);
        assert_eq!(get(&mut e.vm, e.component, "CurrentTarget").unwrap(), Some(Value::Object(Some(e.player))));
        assert_eq!(get(&mut e.vm, e.component, "LastStateUpdateTime").unwrap(), Some(Value::Float(0.5)));
        assert_eq!(get(&mut e.vm, e.mind, "bProvoked").unwrap(), Some(Value::Bool(true)));
        assert_eq!(get(&mut e.vm, e.player, "NumAICurrentlyTargeting").unwrap(), Some(Value::Int(1)));
        let s = state(&e.vm, e.mind).unwrap();
        assert_eq!(s.record(e.player).unwrap().threat, ThreatLevel::SeenInThreatRadius);
        // Script clears bProvoked (Action_Patrol.SetMoveNode): read back before the next tick.
        set(&mut e.vm, e.mind, "bProvoked", Value::Bool(false)).unwrap();
        set(&mut e.vm, e.ai, "Location", vec3(e.vector, [100.0, 0.0, 0.0])).unwrap();
        tick_at(&mut e, &mut h, 0.75);
        assert!(!state(&e.vm, e.mind).unwrap().provoked);
    }
}

/// `WillowMind.NotifyAttackedBy` as a native: without the host it is `NotYet`; with it the attacker is a level-3
/// target and the component's `Last*` fields are written.
#[test]
fn the_attacked_native_provokes() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let mind_class = e.vm.space.heap.get(e.mind).unwrap().class;
        let mut d = FunctionDecl::native(ObjectPath::parse(NOTIFY_ATTACKED_BY).unwrap(), NOTIFY_ATTACKED_BY).with_owner(mind_class);
        d.params = vec![
            decl(&mut e.vm, "Attacker", PropKind::Object { class: mind_class }).with_flags(PropertyDecl::PARAM),
            decl(&mut e.vm, "bDamaged", PropKind::Bool).with_flags(PropertyDecl::PARAM),
        ];
        let f = e.vm.declare_function(d).unwrap();
        Pack.register(&mut e.vm).unwrap();
        set(&mut e.vm, e.player, "Location", vec3(e.vector, [-9000.0, 0.0, 0.0])).unwrap();
        let args = vec![Value::Object(Some(e.player)), Value::Bool(true)];
        let err = e.vm.call(f, Some(e.mind), args.clone()).unwrap_err();
        assert!(matches!(err, VmError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent(_))), "{mode:?}");
        let h: Rc<RefCell<dyn Host>> = Rc::new(RefCell::new(host(&e, 0.0)));
        install(&mut e.vm, h, e.globals).unwrap();
        e.vm.clock.advance(2.0);
        e.vm.call(f, Some(e.mind), args).unwrap();
        let s = state(&e.vm, e.mind).unwrap();
        let r = s.record(e.player).unwrap();
        assert_eq!((r.threat, r.aggro_time, r.forget_time), (ThreatLevel::Provoked, 2.0, 12.0));
        assert_eq!(get(&mut e.vm, e.component, "LastAttacker").unwrap(), Some(Value::Object(Some(e.player))));
        assert_eq!(get(&mut e.vm, e.component, "LastHurtTime").unwrap(), Some(Value::Float(2.0)));
        // Aware 0.1 s after the stamp, not before.
        assert!(!threat::is_aware(&s, 2.05, e.player).unwrap());
        assert!(threat::is_aware(&s, 2.2, e.player).unwrap());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Review r1 of PR #357
// ---------------------------------------------------------------------------------------------------------------

/// A tick whose settings read fails (`TargetingDef` swapped to None) keeps the held state: the records, the target
/// and their times are all there for the next tick.
#[test]
fn a_failed_settings_read_keeps_the_state() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let mut h = host(&e, 1.0);
        tick_at(&mut e, &mut h, 0.25);
        tick_at(&mut e, &mut h, 0.5);
        let before = state(&e.vm, e.mind).unwrap();
        assert_eq!(before.current, Some(e.player));
        set(&mut e.vm, e.component, "TargetingDef", Value::Object(None)).unwrap();
        e.vm.clock.advance(0.25);
        let err = tick_mind(&mut e.vm, &mut h, e.mind, e.globals).unwrap_err();
        assert!(matches!(err, VmError::NotYet(_)), "{mode:?}");
        assert_eq!(state(&e.vm, e.mind).as_ref(), Some(&before), "{mode:?}: nothing lost");
        set(&mut e.vm, e.component, "TargetingDef", Value::Object(Some(e.targeting))).unwrap();
        tick_at(&mut e, &mut h, 1.0);
        assert_eq!(state(&e.vm, e.mind).unwrap().current, Some(e.player));
    }
}

/// G26 step 2 in the adapter: a controller is tested as its pawn (`NotYet` without one); a pawn whose controller has
/// a pawn is tested as that pawn. And the idle counter of an actor without one is 1.
#[test]
fn the_adapter_tests_a_controller_as_its_pawn() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let mut h = host(&e, 0.0);
        let controller = make(&mut e.vm, e.controller_class, "ToyPlayerController_0");
        let mut senses = VmSenses { vm: &mut e.vm, host: &mut h };
        assert_eq!(senses.tested_actor(controller).unwrap(), controller, "{mode:?}: no pawn: tested as itself");
        set(senses.vm, controller, "Pawn", Value::Object(Some(e.player))).unwrap();
        assert_eq!(senses.tested_actor(controller).unwrap(), e.player);
        assert_eq!(senses.tested_actor(e.ai).unwrap(), e.ai, "the mind's pawn is the AI pawn");
        assert_eq!(senses.tested_actor(e.player).unwrap(), e.player, "a controller with no Pawn property");
        let s = settings(senses.vm, e.mind, e.globals).unwrap();
        let c = Component::new(e.ai, s);
        assert!(super::super::targets::valid_target(&c, &mut senses, Some(controller)).unwrap());
        assert_eq!(senses.targeted_by(controller).unwrap(), 1, "no counter: 1");
        assert_eq!(senses.targeted_by(e.player).unwrap(), 0);
    }
}

/// `GetThreatLevel` on a component the adapter has not ticked: built from its settings, so a Friendly target answers
/// `ETL_SeenInThreatRadius` and an enemy `ETL_NoThreat` (no record), each as the installed enum's byte.
#[test]
fn get_threat_level_without_state_keeps_the_friendly_rule() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let component_class = e.vm.space.heap.get(e.component).unwrap().class;
        let mut d = FunctionDecl::native(ObjectPath::parse(GET_THREAT).unwrap(), GET_THREAT).with_owner(component_class);
        d.params = vec![decl(&mut e.vm, "Target", PropKind::Object { class: component_class }).with_flags(PropertyDecl::PARAM)];
        let f = e.vm.declare_function(d).unwrap();
        Pack.register(&mut e.vm).unwrap();
        let h: Rc<RefCell<dyn Host>> = Rc::new(RefCell::new(host(&e, 0.0)));
        install(&mut e.vm, h, e.globals).unwrap();
        set(&mut e.vm, e.component, "MyWillowMind", Value::Object(Some(e.mind))).unwrap();
        assert!(state(&e.vm, e.mind).is_none());
        let enemy = e.vm.call(f, Some(e.component), vec![Value::Object(Some(e.player))]).unwrap().ret;
        assert_eq!(enemy, Value::Byte(1), "{mode:?}: ETL_NoThreat in the toy order");
        let beasts = get(&mut e.vm, e.ai, "Allegiance").unwrap().unwrap();
        set(&mut e.vm, e.player, "Allegiance", beasts).unwrap();
        let friend = e.vm.call(f, Some(e.component), vec![Value::Object(Some(e.player))]).unwrap().ret;
        assert_eq!(friend, Value::Byte(0), "{mode:?}: ETL_SeenInThreatRadius in the toy order");
    }
}

/// `WillowMind.NotifyAttackedBy` (NATIVE_AI_AWARENESS.md, "WillowMind.NotifyAttackedBy", UNVERIFIED): requires a
/// possessed pawn (`mind.Pawn != None`) and a `WillowGame.WillowAIComponent`. In `ParityMode::Off`, `Pawn == None`,
/// `AIComponent == None`, or a non-Willow `AIComponent` is a no-op (matching `WillowAIPawn.TakeDamage` after
/// `PawnDied -> UnPossess`), while an undeclared `Pawn` property still returns `VmError::Script`.
/// `ParityMode::Reference` is unchanged.
#[test]
fn notify_attacked_by_is_no_op_without_pawn_or_willow_component_in_off_only() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let mind_class = e.vm.space.heap.get(e.mind).unwrap().class;
        let mut d = FunctionDecl::native(ObjectPath::parse(NOTIFY_ATTACKED_BY).unwrap(), NOTIFY_ATTACKED_BY)
            .with_owner(mind_class);
        d.params = vec![
            decl(&mut e.vm, "Attacker", PropKind::Object { class: mind_class }).with_flags(PropertyDecl::PARAM),
            decl(&mut e.vm, "bDamaged", PropKind::Bool).with_flags(PropertyDecl::PARAM),
        ];
        let f = e.vm.declare_function(d).unwrap();
        Pack.register(&mut e.vm).unwrap();
        let h: Rc<RefCell<dyn Host>> = Rc::new(RefCell::new(host(&e, 0.0)));
        install(&mut e.vm, h, e.globals).unwrap();
        e.vm.clock.advance(3.0);

        let args = vec![Value::Object(Some(e.player)), Value::Bool(true)];
        // 1. mind.Pawn == None (as after PawnDied -> UnPossess).
        set(&mut e.vm, e.mind, "Pawn", Value::Object(None)).unwrap();
        match mode {
            ParityMode::Off => {
                e.vm.call(f, Some(e.mind), args.clone()).unwrap();
                assert!(state(&e.vm, e.mind).is_none(), "Off: no-op leaves state absent");
                assert_eq!(get(&mut e.vm, e.component, "LastAttacker").unwrap(), Some(Value::Object(None)));
                assert_eq!(get(&mut e.vm, e.component, "LastHurtTime").unwrap(), Some(Value::Float(0.0)));
            }
            ParityMode::Reference => {
                let err = e.vm.call(f, Some(e.mind), args.clone()).unwrap_err();
                assert!(matches!(err, VmError::Script { .. }), "Reference unchanged: {err:?}");
            }
        }

        // 2. mind.AIComponent == None.
        set(&mut e.vm, e.mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
        set(&mut e.vm, e.mind, "AIComponent", Value::Object(None)).unwrap();
        match mode {
            ParityMode::Off => {
                e.vm.call(f, Some(e.mind), args.clone()).unwrap();
                assert!(state(&e.vm, e.mind).is_none());
            }
            ParityMode::Reference => {
                let err = e.vm.call(f, Some(e.mind), args.clone()).unwrap_err();
                assert!(matches!(err, VmError::Script { .. }), "Reference unchanged: {err:?}");
            }
        }

        // 3. mind.AIComponent is not a WillowAIComponent (Off no-op).
        if mode == ParityMode::Off {
            let plain = make(&mut e.vm, e.object, "PlainComp_0");
            set(&mut e.vm, e.mind, "AIComponent", Value::Object(Some(plain))).unwrap();
            e.vm.call(f, Some(e.mind), args.clone()).unwrap();
            assert!(state(&e.vm, e.mind).is_none());

            // 4. Schema mismatch (undeclared Pawn or non-object Pawn) still errors, never silently no-ops.
            let broken = make(&mut e.vm, e.object, "BrokenMind_0");
            let err = e.vm.call(f, Some(broken), args.clone()).unwrap_err();
            assert!(matches!(err, VmError::Script { .. }), "undeclared Pawn still errors: {err:?}");
            let bad_pawn_decl = decl(&mut e.vm, "Pawn", PropKind::Int);
            let bad_pawn_cls = e
                .vm
                .space
                .classes
                .define("Test.BadPawnMind", Some(e.object), vec![bad_pawn_decl])
                .unwrap();
            let bad_mind = make(&mut e.vm, bad_pawn_cls, "BadMind_0");
            let err = e.vm.call(f, Some(bad_mind), args.clone()).unwrap_err();
            assert!(matches!(err, VmError::Script { .. }), "non-object Pawn must error, not no-op: {err:?}");

            // 5. Unloaded/slotless stand-in mind refuses with NotRead without loading.
            let stand_in = e
                .vm
                .space
                .alloc_stand_in(mind_class, "LazyMind_0", Origin::Default { class: mind_class })
                .unwrap();
            let loads_before = e.vm.defs.load_transitions();
            let err = e.vm.call(f, Some(stand_in), args.clone()).unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead),
                "unloaded mind: {err:?}"
            );
            assert_eq!(e.vm.defs.load_transitions(), loads_before);

            // 6. Unloaded/slotless Pawn stand-in refuses with NotRead without loading (PR #909 r1 MED 2).
            let pawn_class = e.vm.space.heap.get(e.ai).unwrap().class;
            let lazy_pawn = e
                .vm
                .space
                .alloc_stand_in(pawn_class, "LazyPawn_0", Origin::Default { class: pawn_class })
                .unwrap();
            set(&mut e.vm, e.mind, "Pawn", Value::Object(Some(lazy_pawn))).unwrap();
            set(&mut e.vm, e.mind, "AIComponent", Value::Object(Some(e.component))).unwrap();
            let err = e.vm.call(f, Some(e.mind), args.clone()).unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead),
                "unloaded pawn: {err:?}"
            );
            assert_eq!(e.vm.defs.load_transitions(), loads_before);

            // 7. Unloaded/slotless AIComponent stand-in refuses with NotRead without loading (PR #909 r1 MED 2).
            let comp_class = e.vm.space.heap.get(e.component).unwrap().class;
            let lazy_comp = e
                .vm
                .space
                .alloc_stand_in(comp_class, "LazyComp_0", Origin::Default { class: comp_class })
                .unwrap();
            set(&mut e.vm, e.mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
            set(&mut e.vm, e.mind, "AIComponent", Value::Object(Some(lazy_comp))).unwrap();
            let err = e.vm.call(f, Some(e.mind), args.clone()).unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead),
                "unloaded component: {err:?}"
            );
            assert_eq!(e.vm.defs.load_transitions(), loads_before);

            // 8. Explicit WorldInfo == None in Off is a write-free no-op before `take` (PR #909 r1 MED 3).
            let no_world_mind = make(&mut e.vm, mind_class, "NoWorldMind_0");
            set(&mut e.vm, no_world_mind, "WorldInfo", Value::Object(None)).unwrap();
            set(&mut e.vm, no_world_mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
            set(&mut e.vm, no_world_mind, "AIComponent", Value::Object(Some(e.component))).unwrap();
            let writes_before = e.vm.space.heap.committed_writes();
            e.vm.call(f, Some(no_world_mind), args.clone()).unwrap();
            assert!(state(&e.vm, no_world_mind).is_none(), "no-world Off call skips take");
            assert_eq!(e.vm.space.heap.committed_writes(), writes_before, "no-world Off call writes nothing");

            // 9. Mind with NO WorldInfo property and neither world service refuses write-free with LayerAbsent
            // (PR #909 r2 MED 3: requires positive evidence of a world).
            let worldless_cls = class(
                &mut e.vm,
                "Test.WorldlessWillowMind",
                e.object,
                &[
                    ("Pawn", PropKind::Object { class: e.object }),
                    ("AIComponent", PropKind::Object { class: e.object }),
                ],
            );
            let worldless_mind = make(&mut e.vm, worldless_cls, "WorldlessMind_0");
            set(&mut e.vm, worldless_mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
            set(&mut e.vm, worldless_mind, "AIComponent", Value::Object(Some(e.component))).unwrap();
            let writes_before = e.vm.space.heap.committed_writes();
            let err = e.vm.call(f, Some(worldless_mind), args).unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
                "worldless Off mind must refuse write-free with LayerAbsent: {err:?}"
            );
            assert!(state(&e.vm, worldless_mind).is_none(), "worldless Off refusal creates no state");
            assert_eq!(e.vm.space.heap.committed_writes(), writes_before, "worldless Off refusal writes nothing");
        }
    }
}

/// PR #909 r1 MED 1 + r2 MED 1/2:
/// - In `ParityMode::Off`, a refused `NotifyAttackedBy` (e.g. `LayerAbsent` exposure) runs on a working copy and
///   leaves cached awareness (including cached `settings` when `TargetSearchRadius` changed before the refused call)
///   and reflected `Last*` fields untouched so retries still refuse cleanly.
/// - In `ParityMode::Reference`, pre-#909 behavior is preserved unchanged (the adapter publishes the component and
///   writes `Last*` fields before returning the exposure error).
#[test]
fn notify_attacked_by_discards_incomplete_record_when_exposure_refuses() {
    struct RefusingExposureHost {
        registry: Rc<RefCell<Vec<ObjRef>>>,
    }
    impl Host for RefusingExposureHost {
        fn exposure(&mut self, _vm: &mut Vm, _viewer: ObjRef, _target: ObjRef) -> Result<f32, VmError> {
            Err(ow_core::NotYet::layer_absent("visibility", "test host", RECORD_AWARENESS).into())
        }
        fn targetables(&mut self, _vm: &mut Vm) -> Result<Vec<ObjRef>, VmError> {
            Ok(self.registry.borrow().clone())
        }
        fn can_be_targeted(&mut self, _vm: &mut Vm, _actor: ObjRef) -> Result<bool, VmError> {
            Ok(true)
        }
    }

    for mode in [ParityMode::Off, ParityMode::Reference] {
        for pre_ticked in [false, true] {
            let mut e = env(mode);
            let mind_class = e.vm.space.heap.get(e.mind).unwrap().class;
            let mut d = FunctionDecl::native(ObjectPath::parse(NOTIFY_ATTACKED_BY).unwrap(), NOTIFY_ATTACKED_BY)
                .with_owner(mind_class);
            d.params = vec![
                decl(&mut e.vm, "Attacker", PropKind::Object { class: mind_class }).with_flags(PropertyDecl::PARAM),
                decl(&mut e.vm, "bDamaged", PropKind::Bool).with_flags(PropertyDecl::PARAM),
            ];
            let f = e.vm.declare_function(d).unwrap();
            Pack.register(&mut e.vm).unwrap();
            let registry = Rc::new(RefCell::new(if pre_ticked {
                vec![e.ai]
            } else {
                vec![e.ai, e.player]
            }));
            let h: Rc<RefCell<dyn Host>> = Rc::new(RefCell::new(RefusingExposureHost {
                registry: registry.clone(),
            }));
            install(&mut e.vm, h.clone(), e.globals).unwrap();
            if pre_ticked {
                e.vm.clock.advance(1.0);
                let mut borrow_h = h.borrow_mut();
                tick_mind(&mut e.vm, &mut *borrow_h, e.mind, e.globals).unwrap();
                assert!(state(&e.vm, e.mind).is_some(), "pre_ticked populates held state");
                registry.borrow_mut().push(e.player);
            }
            let cached_before = state(&e.vm, e.mind);
            if mode == ParityMode::Off && pre_ticked {
                // Mutate TargetSearchRadius before the refused Off call; cached settings must stay untouched (r2 MED 1).
                set(&mut e.vm, e.aidef, "TargetSearchRadius", Value::Float(9876.0)).unwrap();
            }
            e.vm.clock.advance(2.0);

            let args = vec![Value::Object(Some(e.player)), Value::Bool(true)];
            match mode {
                ParityMode::Off => {
                    let writes_before = e.vm.space.heap.committed_writes();
                    for attempt in 1..=2 {
                        let err = e.vm.call(f, Some(e.mind), args.clone()).unwrap_err();
                        assert!(
                            matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
                            "Off pre_ticked={pre_ticked} attempt {attempt}: {err:?}"
                        );
                        assert_eq!(
                            state(&e.vm, e.mind),
                            cached_before,
                            "Off pre_ticked={pre_ticked} attempt {attempt}: cached state (incl. settings) must not change"
                        );
                        assert_eq!(e.vm.space.heap.committed_writes(), writes_before);
                        assert_eq!(get(&mut e.vm, e.mind, "bProvoked").unwrap(), Some(Value::Bool(false)));
                        assert_eq!(get(&mut e.vm, e.component, "LastAttacker").unwrap(), Some(Value::Object(None)));
                    }
                }
                ParityMode::Reference => {
                    // Pre-#909 Reference parity: exposure refusal still publishes the pushed record and runs `put`.
                    let err = e.vm.call(f, Some(e.mind), args).unwrap_err();
                    assert!(
                        matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
                        "Reference pre_ticked={pre_ticked}: {err:?}"
                    );
                    assert!(
                        state(&e.vm, e.mind).and_then(|s| s.record(e.player).cloned()).is_some(),
                        "Reference pre_ticked={pre_ticked}: preserves pre-#909 state publication on exposure error"
                    );
                }
            }
        }
    }
}

/// PR #909 r1 MED 5: `ow_combat::hit::adopt` in `ParityMode::Off` binds `AIComponent.MyWillowMind`, so
/// `WillowAIComponent.GetThreatLevel` resolves cleanly before the first awareness tick or attack notification.
#[test]
fn adopt_off_binds_my_willow_mind_for_get_threat_level_before_first_tick() {
    use ow_package::testkit::script::{Asm, FunctionSpec, Param};

    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    let empty_script = |t: &mut ScriptToy, owner: i32, name: &str, params: &[Param]| {
        t.function(owner, name, params, None, &[], &FunctionSpec::new(SCRIPT, name), |_| {
            let mut a = Asm::new();
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
    };

    let mut w = ScriptToy::with_imports(&[
        "Class",
        "Enum",
        "Function",
        "ObjectProperty",
        "ByteProperty",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
    ]);
    let obj = w.class("Object", 0);
    let actor = w.class("Actor", obj);
    w.prop("Byte", actor, "Role", 0, 0);
    w.prop("Object", actor, "WorldInfo", 0, obj);
    let wi_cls = w.class("WorldInfo", actor);
    let _ = wi_cls;
    let allegiance_cls = w.class("PawnAllegiance", obj);
    w.prop("Byte", allegiance_cls, "SelfOpinion", 0, 0);
    w.prop("Byte", allegiance_cls, "DefaultOpinion", 0, 0);
    let pawn_cls = w.class("WillowAIPawn", actor);
    w.prop("Int", pawn_cls, "ExpLevel", 0, 0);
    w.prop("Int", pawn_cls, "GameStage", 0, 0);
    w.prop("Object", pawn_cls, "AIClass", 0, obj);
    w.prop("Object", pawn_cls, "Controller", 0, obj);
    w.prop("Object", pawn_cls, "MyWillowMind", 0, obj);
    w.prop("Object", pawn_cls, "Allegiance", 0, allegiance_cls);
    let mind_cls = w.class("WillowMind", actor);
    w.prop("Object", mind_cls, "AIClass", 0, obj);
    w.prop("Object", mind_cls, "Pawn", 0, obj);
    w.prop("Object", mind_cls, "AIComponent", 0, obj);
    w.prop("Object", mind_cls, "MyWillowPawn", 0, obj);
    w.prop("Object", mind_cls, "CharacterClass", 0, obj);
    w.prop("Float", mind_cls, "SightViewCone", 0, 0);
    w.prop("Float", mind_cls, "MinAggroTimeToConsiderAwareOfTarget", 0, 0);
    empty_script(&mut w, mind_cls, "InitializeCharacterClass", &[]);
    let targeting_cls = w.class("AITargetingDefinition", obj);
    let ai_def_cls = w.class("WillowAIDefinition", obj);
    w.prop("Object", ai_def_cls, "TargetingDef", 0, targeting_cls);
    w.prop("Float", ai_def_cls, "TargetSearchRadius", 0, 0);
    let comp_cls = w.class("WillowAIComponent", obj);
    w.prop("Object", comp_cls, "MyWillowMind", 0, obj);
    w.prop("Object", comp_cls, "AIDef", 0, ai_def_cls);
    w.prop("Object", comp_cls, "TargetingDef", 0, targeting_cls);
    w.prop("Float", comp_cls, "UpdateRate", 0, 0);
    let values = ["ETL_SeenInThreatRadius", "ETL_NoThreat", "ETL_InThreatRadius", "ETL_Provoked"];
    let mut payload = 0i32.to_le_bytes().to_vec();
    payload.extend_from_slice(&w.none);
    payload.extend(0i32.to_le_bytes());
    payload.extend((values.len() as i32).to_le_bytes());
    for v in values {
        payload.extend(w.p.fname(v, 0));
    }
    let mut enum_exp = Export::new(w.import("Enum"), "EThreatLevel", payload);
    enum_exp.outer = comp_cls;
    w.p.add_export_with(enum_exp);
    let ai_class_def = w.class("AIClassDefinition", obj);
    w.prop("Object", ai_class_def, "HealthPoolDefinition", 0, obj);
    w.prop("Object", ai_class_def, "AIDef", 0, ai_def_cls);
    let hp_def_cls = w.class("ResourcePoolDefinition", obj);
    let globals_cls = w.class("WillowGlobals", obj);
    w.prop("Float", globals_cls, "AICloseThreatRadius", 0, 0);
    let _ = hp_def_cls;
    let wg_bytes = w.p.build();

    let dir = std::env::temp_dir().join(format!(
        "ow-ai-adopt-get-threat-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files: [(&str, &[u8]); 1] = [("WillowGame.upk", &wg_bytes)];
    let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), store, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);

    let comp_id = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let obj_id = vm.find_class("WillowGame.Object").unwrap();
    let mut d = FunctionDecl::native(ObjectPath::parse(GET_THREAT).unwrap(), GET_THREAT).with_owner(comp_id);
    d.params = vec![decl(&mut vm, "Target", PropKind::Object { class: obj_id }).with_flags(PropertyDecl::PARAM)];
    let f = vm.declare_function(d).unwrap();
    Pack.register(&mut vm).unwrap();

    let wi_id = vm.find_class("WillowGame.WorldInfo").unwrap();
    let world_info = vm.space.alloc(wi_id, "WorldInfo_0", None, Origin::Runtime).unwrap();
    let cs = vm.add_service(ow_combat::hit::CombatState::default()).unwrap();
    cs.borrow_mut().world = Some(world_info);

    let pawn_id = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let ai_pawn = vm.space.alloc(pawn_id, "ToyAI", None, Origin::Runtime).unwrap();
    let player_pawn = vm.space.alloc(pawn_id, "ToyPlayer", None, Origin::Runtime).unwrap();
    let allegiance_id = vm.find_class("WillowGame.PawnAllegiance").unwrap();
    let beasts = vm.space.alloc(allegiance_id, "Beasts", None, Origin::Runtime).unwrap();
    let players = vm.space.alloc(allegiance_id, "Players", None, Origin::Runtime).unwrap();
    for a in [beasts, players] {
        set(&mut vm, a, "SelfOpinion", Value::Byte(2)).unwrap();
        set(&mut vm, a, "DefaultOpinion", Value::Byte(0)).unwrap();
    }
    set(&mut vm, ai_pawn, "Allegiance", Value::Object(Some(beasts))).unwrap();
    set(&mut vm, player_pawn, "Allegiance", Value::Object(Some(players))).unwrap();

    let ai_cls_id = vm.find_class("WillowGame.AIClassDefinition").unwrap();
    let hp_id = vm.find_class("WillowGame.ResourcePoolDefinition").unwrap();
    let ai_def_id = vm.find_class("WillowGame.WillowAIDefinition").unwrap();
    let tgt_id = vm.find_class("WillowGame.AITargetingDefinition").unwrap();
    let globals_id = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let ai_cls_obj = vm.space.alloc(ai_cls_id, "ToyAIClass", None, Origin::Runtime).unwrap();
    let hp_obj = vm.space.alloc(hp_id, "HP_0", None, Origin::Runtime).unwrap();
    let ai_def_obj = vm.space.alloc(ai_def_id, "AIDef_0", None, Origin::Runtime).unwrap();
    let tgt_obj = vm.space.alloc(tgt_id, "Targeting_0", None, Origin::Runtime).unwrap();
    let globals = vm.space.alloc(globals_id, "Globals_0", None, Origin::Runtime).unwrap();
    set(&mut vm, ai_def_obj, "TargetingDef", Value::Object(Some(tgt_obj))).unwrap();
    set(&mut vm, ai_cls_obj, "HealthPoolDefinition", Value::Object(Some(hp_obj))).unwrap();
    set(&mut vm, ai_cls_obj, "AIDef", Value::Object(Some(ai_def_obj))).unwrap();
    set(&mut vm, ai_pawn, "AIClass", Value::Object(Some(ai_cls_obj))).unwrap();

    let enemy = ow_combat::hit::adopt(&mut vm, ai_pawn, 4, 4).unwrap();
    let component = object(&mut vm, enemy.mind, "AIComponent").unwrap().unwrap();
    assert_eq!(object(&mut vm, component, "MyWillowMind").unwrap(), Some(enemy.mind));
    assert_eq!(
        object(&mut vm, component, "AIDef").unwrap(),
        None,
        "adopt leaves AIComponent.AIDef None (NATIVE_AI_CLEAR_STATE.md §1.6)"
    );
    assert!(state(&vm, enemy.mind).is_none(), "no tick or attack yet");

    let h: Rc<RefCell<dyn Host>> = Rc::new(RefCell::new(ToyHost {
        exposure: DetMap::default(),
        registry: vec![ai_pawn, player_pawn],
    }));
    install(&mut vm, h, globals).unwrap();

    let enemy_threat = vm
        .call(f, Some(component), vec![Value::Object(Some(player_pawn))])
        .unwrap()
        .ret;
    assert_eq!(enemy_threat, Value::Byte(1), "ETL_NoThreat before first tick");
    set(&mut vm, player_pawn, "Allegiance", Value::Object(Some(beasts))).unwrap();
    let friend_threat = vm
        .call(f, Some(component), vec![Value::Object(Some(player_pawn))])
        .unwrap()
        .ret;
    assert_eq!(friend_threat, Value::Byte(0), "ETL_SeenInThreatRadius for friendly target before first tick");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PR #909 r1 MED 4: `WillowMind.IsAwareOfTarget` requires the awareness host in `ParityMode::Off` for any non-null
/// target (returning `LayerAbsent` instead of silent `false` when no host is installed), while `None` returns `false`
/// and `ParityMode::Reference` stays unchanged.
#[test]
fn is_aware_of_target_requires_host_in_off_for_non_null_target() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let mind_class = e.vm.space.heap.get(e.mind).unwrap().class;
        let mut d = FunctionDecl::native(ObjectPath::parse(IS_AWARE).unwrap(), IS_AWARE).with_owner(mind_class);
        d.params = vec![
            decl(&mut e.vm, "PotentialTarget", PropKind::Object { class: e.object }).with_flags(PropertyDecl::PARAM),
        ];
        d = d.with_result(decl(&mut e.vm, "ReturnValue", PropKind::Bool));
        let f = e.vm.declare_function(d).unwrap();
        Pack.register(&mut e.vm).unwrap();

        // None target is always false even without host.
        assert_eq!(
            e.vm.call(f, Some(e.mind), vec![Value::Object(None)]).unwrap().ret,
            Value::Bool(false)
        );

        let call_target = e.vm.call(f, Some(e.mind), vec![Value::Object(Some(e.player))]);
        match mode {
            ParityMode::Off => {
                let err = call_target.unwrap_err();
                assert!(
                    matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
                    "Off without awareness host must return LayerAbsent: {err:?}"
                );
                let h: Rc<RefCell<dyn Host>> = Rc::new(RefCell::new(host(&e, 0.0)));
                install(&mut e.vm, h, e.globals).unwrap();
                assert_eq!(
                    e.vm.call(f, Some(e.mind), vec![Value::Object(Some(e.player))]).unwrap().ret,
                    Value::Bool(false)
                );
            }
            ParityMode::Reference => {
                assert_eq!(call_target.unwrap().ret, Value::Bool(false));
            }
        }
    }
}

/// Pre-Sol audit (`NATIVE_AI_CLEAR_STATE.md` §1.6): `settings()`'s `AIClass.AIDef` fallback is Off-only (leaving
/// `AIComponent.AIDef == None` and `ParityMode::Reference` unchanged) and refuses slotless/unloaded `AIClass` or
/// `AIClass.AIDef` cleanly with `NotYet { NotRead }` and zero lazy loads.
#[test]
fn settings_aidef_fallback_is_off_only_and_refuses_slotless_without_loading() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut e = env(mode);
        let obj = e.object;
        let o = PropKind::Object { class: obj };
        let ai_class_ty = class(&mut e.vm, "Toy.ToyAIClassDef", obj, &[("AIDef", o.clone())]);
        let mind_base = e.vm.space.heap.get(e.mind).unwrap().class;
        let mind_sub = class(
            &mut e.vm,
            "Toy.ToyWillowMindWithClass",
            mind_base,
            &[("AIClass", o)],
        );
        let mind = make(&mut e.vm, mind_sub, "MindWithClass_0");
        set(&mut e.vm, mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
        set(&mut e.vm, mind, "MyWillowPawn", Value::Object(Some(e.ai))).unwrap();
        set(&mut e.vm, mind, "AIComponent", Value::Object(Some(e.component))).unwrap();
        set(&mut e.vm, e.component, "AIDef", Value::Object(None)).unwrap();

        let ai_cls = make(&mut e.vm, ai_class_ty, "AIClass_0");
        set(&mut e.vm, ai_cls, "AIDef", Value::Object(Some(e.aidef))).unwrap();
        set(&mut e.vm, mind, "AIClass", Value::Object(Some(ai_cls))).unwrap();

        match mode {
            ParityMode::Off => {
                let s = settings(&mut e.vm, mind, e.globals).unwrap();
                assert_eq!(s.search_radius, 4000.0);
                assert_eq!(object(&mut e.vm, e.component, "AIDef").unwrap(), None);

                // Slotless AIClass.AIDef refuses cleanly with NotRead and 0 loads.
                let aidef_ty = e.vm.space.heap.get(e.aidef).unwrap().class;
                let slotless_def = e
                    .vm
                    .space
                    .alloc_stand_in(aidef_ty, "SlotlessAIDef", Origin::Default { class: aidef_ty })
                    .unwrap();
                set(&mut e.vm, ai_cls, "AIDef", Value::Object(Some(slotless_def))).unwrap();
                let loads = e.vm.defs.load_transitions();
                let err = settings(&mut e.vm, mind, e.globals).unwrap_err();
                assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
                assert_eq!(e.vm.defs.load_transitions(), loads);

                // Slotless AIClass refuses cleanly with NotRead and 0 loads.
                let slotless_cls = e
                    .vm
                    .space
                    .alloc_stand_in(ai_class_ty, "SlotlessAIClass", Origin::Default { class: ai_class_ty })
                    .unwrap();
                set(&mut e.vm, mind, "AIClass", Value::Object(Some(slotless_cls))).unwrap();
                let loads = e.vm.defs.load_transitions();
                let err = settings(&mut e.vm, mind, e.globals).unwrap_err();
                assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
                assert_eq!(e.vm.defs.load_transitions(), loads);

                // PR #909 r2 LOW 5: fixed-array (array_dim > 1) or wrong-kind AIClass / AIDef declarations return
                // VmError::Script rather than silently reading element 0 or returning NotRead.
                let mut arr_decl = decl(&mut e.vm, "AIClass", PropKind::Object { class: obj });
                arr_decl.array_dim = 2;
                let arr_mind_cls = e
                    .vm
                    .space
                    .classes
                    .define("Toy.ArrAIClassMind", Some(mind_base), vec![arr_decl])
                    .unwrap();
                let arr_mind = make(&mut e.vm, arr_mind_cls, "ArrMind_0");
                set(&mut e.vm, arr_mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
                set(&mut e.vm, arr_mind, "AIComponent", Value::Object(Some(e.component))).unwrap();
                let err = settings(&mut e.vm, arr_mind, e.globals).unwrap_err();
                assert!(matches!(err, VmError::Script { .. }), "fixed-array AIClass must error: {err:?}");

                let int_mind_cls = class(&mut e.vm, "Toy.IntAIClassMind", mind_base, &[("AIClass", PropKind::Int)]);
                let int_mind = make(&mut e.vm, int_mind_cls, "IntMind_0");
                set(&mut e.vm, int_mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
                set(&mut e.vm, int_mind, "AIComponent", Value::Object(Some(e.component))).unwrap();
                let err = settings(&mut e.vm, int_mind, e.globals).unwrap_err();
                assert!(matches!(err, VmError::Script { .. }), "int AIClass must error: {err:?}");

                let mut arr_def_decl = decl(&mut e.vm, "AIDef", PropKind::Object { class: obj });
                arr_def_decl.array_dim = 2;
                let arr_def_cls = e
                    .vm
                    .space
                    .classes
                    .define("Toy.ArrAIDefClass", Some(obj), vec![arr_def_decl])
                    .unwrap();
                let bad_ai_cls = make(&mut e.vm, arr_def_cls, "BadAIClass_0");
                set(&mut e.vm, mind, "AIClass", Value::Object(Some(bad_ai_cls))).unwrap();
                let err = settings(&mut e.vm, mind, e.globals).unwrap_err();
                assert!(matches!(err, VmError::Script { .. }), "fixed-array AIDef must error: {err:?}");
            }
            ParityMode::Reference => {
                let err = settings(&mut e.vm, mind, e.globals).unwrap_err();
                assert!(
                    matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
                    "Reference must not fall back to AIClass.AIDef: {err:?}"
                );
            }
        }
    }
}

/// PR #909 r3 MED: in Off `mind_attacked_by`, if a reflected `Last*` write fails `Heap::check_write_in` (e.g.
/// `LastHurtTime` declared as `Int`, rejecting the float), neither cached awareness (`Minds`) nor earlier reflected
/// fields (`LastAttackedTime`, `CurrentTarget`, etc.) may be mutated.
#[test]
fn off_mind_attacked_by_preflights_last_writes_before_publishing_cache() {
    let mut e = env(ParityMode::Off);
    let world_cls = class(&mut e.vm, "Toy.WorldInfoR3", e.object, &[]);
    let world_obj = make(&mut e.vm, world_cls, "WorldInfoR3_0");
    let mind_base = e.vm.space.heap.get(e.mind).unwrap().class;
    let mind_cls = class(
        &mut e.vm,
        "Toy.WillowMindWithWorldR3",
        mind_base,
        &[("WorldInfo", PropKind::Object { class: world_cls })],
    );
    let comp_base = e.vm.space.heap.get(e.component).unwrap().class;
    let bad_comp_cls = class(
        &mut e.vm,
        "Toy.WillowAICompIntLastHurt",
        comp_base,
        &[("LastHurtTime", PropKind::Int)],
    );
    let mind = make(&mut e.vm, mind_cls, "MindR3_0");
    let bad_comp = make(&mut e.vm, bad_comp_cls, "BadCompR3_0");
    set(&mut e.vm, bad_comp, "AIDef", Value::Object(Some(e.aidef))).unwrap();
    set(&mut e.vm, bad_comp, "TargetingDef", Value::Object(Some(e.targeting))).unwrap();
    set(&mut e.vm, bad_comp, "UpdateRate", Value::Float(0.25)).unwrap();
    set(&mut e.vm, bad_comp, "LastAttackedTime", Value::Float(1.5)).unwrap();
    set(&mut e.vm, mind, "WorldInfo", Value::Object(Some(world_obj))).unwrap();
    set(&mut e.vm, mind, "Pawn", Value::Object(Some(e.ai))).unwrap();
    set(&mut e.vm, mind, "MyWillowPawn", Value::Object(Some(e.ai))).unwrap();
    set(&mut e.vm, mind, "AIComponent", Value::Object(Some(bad_comp))).unwrap();
    set(&mut e.vm, mind, "SightViewCone", Value::Float(0.5)).unwrap();
    set(&mut e.vm, mind, "MinAggroTimeToConsiderAwareOfTarget", Value::Float(2.0)).unwrap();

    // Seed a cached awareness entry in Minds via tick_mind first so we verify an existing cache entry stays untouched.
    let mut host = ToyHost {
        exposure: DetMap::default(),
        registry: Vec::new(),
    };
    e.vm.clock.advance(5.0);
    tick_mind(&mut e.vm, &mut host, mind, e.globals).unwrap();
    let cached_before = state(&e.vm, mind).expect("cached awareness before");
    assert_eq!(cached_before.last_attacked_time, 0.0);
    assert!(cached_before.records.is_empty());

    e.vm.clock.advance(4.0);
    host.exposure.insert(e.player, 1.0);
    let writes_before = e.vm.space.heap.committed_writes();
    let err = mind_attacked_by(&mut e.vm, &mut host, mind, e.globals, Some(e.player), true).unwrap_err();
    assert!(matches!(err, VmError::Heap(_)), "expected Heap write-check error, got {err:?}");
    assert_eq!(e.vm.space.heap.committed_writes(), writes_before, "zero heap writes on rejected LastHurtTime");
    assert_eq!(
        get(&mut e.vm, bad_comp, "LastAttackedTime").unwrap(),
        Some(Value::Float(1.5)),
        "LastAttackedTime must remain unchanged"
    );
    let cached_after = state(&e.vm, mind).expect("cached awareness after");
    assert_eq!(cached_after.last_attacked_time, cached_before.last_attacked_time);
    assert_eq!(cached_after.last_hurt_time, cached_before.last_hurt_time);
    assert_eq!(cached_after.last_attacker, cached_before.last_attacker);
    assert_eq!(cached_after.records.len(), cached_before.records.len());
}

/// Pre-Sol audit (#989): `targeted_by_if_countable` refuses direct and archetype-inherited skipped
/// `NumAICurrentlyTargeting` write-free with `NotYet { NotRead }` in `ParityMode::Off`, while leaving
/// `ParityMode::Reference` untouched.
#[test]
fn targeted_by_if_countable_refuses_direct_and_inherited_skipped_count_in_off() {
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints};

    let core_bytes = {
        let mut d = Declarations::new(&["Int"]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let wg_bytes = {
        let mut d = Declarations::new(&["Int", "Byte"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", core_imp, "Object");
        let pawn = d.cls("WillowPawn", obj);
        d.prop("Int", pawn, "NumAICurrentlyTargeting", 0);
        d.default_object(pawn, "WillowPawn");
        d.build()
    };
    let defs_bytes = {
        let mut p = PackageBuilder::new_empty();
        p.names(["None", "NumAICurrentlyTargeting", "FloatProperty"]);
        let wg = p.add_import("Core", "Package", 0, "WillowGame");
        let pawn_cls = p.add_import("Core", "Class", wg, "WillowPawn");
        let mut direct_body = vec![0u8; 4];
        direct_body.extend(p.tag("NumAICurrentlyTargeting", "FloatProperty", &ints(&[0])));
        direct_body.extend(p.none());
        let direct_idx = p.add_export_with(Export::new(pawn_cls, "DirectSkipPawn", direct_body));
        let mut child_body = vec![0u8; 4];
        child_body.extend(p.none());
        let mut child = Export::new(pawn_cls, "InheritedSkipPawn", child_body);
        child.archetype = direct_idx;
        p.add_export_with(child);
        p.build()
    };
    let _ = ints(&[]);

    for (label, path) in [
        ("direct", "SkipPawn.DirectSkipPawn"),
        ("inherited", "SkipPawn.InheritedSkipPawn"),
    ] {
        let dir = std::env::temp_dir().join(format!(
            "ow-ai-skip-{}-{label}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let files: [(&str, &[u8]); 3] = [
            ("Core.upk", &core_bytes),
            ("WillowGame.upk", &wg_bytes),
            ("SkipPawn.upk", &defs_bytes),
        ];
        let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            store,
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let h = vm.defs.find(&mut vm.space, &ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        let pawn = vm.defs.load(&mut vm.space, h).unwrap();
        let pawn_cls = vm.space.heap.get(pawn).unwrap().class;
        let prop = vm.space.prop(pawn_cls, "NumAICurrentlyTargeting").unwrap();
        assert!(vm.defs.is_skipped_or_inherited(&vm.space, pawn, prop), "{label}");
        if label == "inherited" {
            assert!(!vm.defs.is_skipped(&vm.space, pawn, prop));
        }
        let mut host = ToyHost {
            exposure: DetMap::default(),
            registry: Vec::new(),
        };
        let writes = vm.space.heap.committed_writes();
        let loads = vm.defs.load_transitions();
        let err = {
            let mut senses = VmSenses { vm: &mut vm, host: &mut host };
            senses.targeted_by_if_countable(pawn).unwrap_err()
        };
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "{label}: expected NotRead, got {err:?}"
        );
        assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), (writes, loads));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Reference mode stays untouched (no Off skip refusal).
    let dir = std::env::temp_dir().join(format!(
        "ow-ai-skip-ref-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files: [(&str, &[u8]); 3] = [
        ("Core.upk", &core_bytes),
        ("WillowGame.upk", &wg_bytes),
        ("SkipPawn.upk", &defs_bytes),
    ];
    let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        store,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    let h = vm.defs.find(&mut vm.space, &ObjectPath::parse("SkipPawn.DirectSkipPawn").unwrap()).unwrap().unwrap();
    let pawn = vm.defs.load(&mut vm.space, h).unwrap();
    let mut host = ToyHost {
        exposure: DetMap::default(),
        registry: Vec::new(),
    };
    let count = {
        let mut senses = VmSenses { vm: &mut vm, host: &mut host };
        senses.targeted_by_if_countable(pawn).unwrap()
    };
    assert_eq!(count, Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}
