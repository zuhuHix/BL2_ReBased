//! `SetDefaultPhysics` past its gates on invented packages (AGENTS.md rule 9; NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md
//! section 6, tests 1 to 4). The class and field names are the packages'; every value is invented. `Physics` is a byte
//! of an invented `EPhysics` whose names are the engine's, so the rule names its modes. AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::reflect::toy_array_of;
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::{StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_world::world::set_physics::{BASE_TRACE, NAV_MESH};
use ow_world::world::{BalanceState, World};

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC_NATIVE: u32 = 0x400 | 0x2000 | 0x20000;
const PHYSICS: [&str; 13] = [
    "PHYS_None",
    "PHYS_Walking",
    "PHYS_Falling",
    "PHYS_Swimming",
    "PHYS_Flying",
    "PHYS_Rotating",
    "PHYS_Projectile",
    "PHYS_Interpolating",
    "PHYS_Spider",
    "PHYS_Ladder",
    "PHYS_RigidBody",
    "PHYS_SoftBody",
    "PHYS_NavMeshWalking",
];
const NONE: u8 = 0;
const WALKING: u8 = 1;
const FALLING: u8 = 2;
const FLYING: u8 = 4;
const NAV_MESH_WALKING: u8 = 12;

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Byte", "Bool", "Object", "Float", "Struct", "Int", "Array", "Name"]);
    let object = t.class("Object", 0);
    let opt = ow_package::testkit::script::CPF_OPT;
    let goto_spec = FunctionSpec::new(NATIVE, "GotoState");
    t.function(
        object,
        "GotoState",
        &[
            Param { flags: opt, ..Param::new("Name", "NewState") },
            Param { flags: opt, ..Param::new("Name", "Label") },
            Param { flags: opt, ..Param::new("Bool", "bForceEvents") },
            Param { flags: opt, ..Param::new("Bool", "bKeepStack") },
        ],
        None,
        &[],
        &goto_spec,
        |_| None,
    );
    let actor = t.class("Actor", object);
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    payload.extend(ints(&[0, PHYSICS.len() as i32]));
    for v in PHYSICS {
        payload.extend_from_slice(&t.p.fname(v, 0));
    }
    let mut e = Export::new(t.import("Enum"), "EPhysics", payload);
    e.outer = actor;
    let physics = t.p.add_export_with(e);
    t.prop("Byte", actor, "Physics", 0, physics);
    for f in ["Base", "PhysicsVolume", "CollisionComponent"] {
        t.prop("Object", actor, f, 0, object);
    }
    for f in [
        "bCollideWorld",
        "bCollideActors",
        "bBlockActors",
        "bIgnoreEncroachers",
        "bHardAttach",
        "bTearOff",
        "bNetDirty",
    ] {
        t.prop("Bool", actor, f, 0, 0);
    }
    toy_array_of(&mut t, actor, "Touching", "Object", actor);
    toy_array_of(&mut t, actor, "Components", "Object", object);
    toy_array_of(&mut t, actor, "AllComponents", "Object", object);
    t.prop("Byte", actor, "Role", 0, 0);
    let spec = FunctionSpec::new(NATIVE, "SetPhysics");
    t.function(actor, "SetPhysics", &[Param::new("Byte", "NewPhysics")], None, &[], &spec, |_| None);
    let pawn = t.class("Pawn", actor);
    for f in ["bNotifyStopFalling", "bNotifyBeginFalling", "bNotifyBeginWalking", "bNotifyStopWalking"] {
        t.prop("Bool", pawn, f, 0, 0);
    }
    t.class("Controller", actor);
    t.build()
}

fn willow() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Byte", "Bool", "Object", "Float", "Struct", "Int"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
    let controller = t.p.add_import("Core", "Class", engine, "Controller");
    let willow_pawn = t.class("WillowPawn", pawn);
    t.prop("Byte", willow_pawn, "bCloaked", 0, 0);
    for f in ["BodyClass", "SMComponent"] {
        t.prop("Object", willow_pawn, f, 0, object);
    }
    // A pool reference with the four fields the port's pool handle rule reads (all None: no live pool).
    let shield_ref = ow_package::testkit::reflect::toy_struct(&mut t, willow_pawn, "ToyShieldRef", None);
    t.prop("Object", shield_ref, "PoolManager", 0, object);
    t.prop("Byte", shield_ref, "PoolIndexInManager", 0, 0);
    t.prop("Byte", shield_ref, "PoolGUID", 0, 0);
    t.prop("Object", shield_ref, "Data", 0, object);
    t.prop("Struct", willow_pawn, "ShieldArmor", 0, shield_ref);
    for f in ["ShieldVar", "ShieldMaxVar"] {
        t.prop("Float", willow_pawn, f, 0, 0);
    }
    let can = FunctionSpec::new(STATIC_NATIVE, "StaticCanCloak");
    t.function(willow_pawn, "StaticCanCloak", &[], Some(("Bool", 0)), &[], &can, |_| None);
    let set = FunctionSpec::new(STATIC_NATIVE, "StaticSetCanCloak");
    t.function(willow_pawn, "StaticSetCanCloak", &[Param::new("Bool", "bCanCloak")], None, &[], &set, |_| None);
    let ai = t.class("WillowAIPawn", willow_pawn);
    for f in ["AIClass", "MyWillowMind"] {
        t.prop("Object", ai, f, 0, object);
    }
    let class = t.class("AIClassDefinition", object);
    t.prop("Bool", class, "bIsTurret", 0, 0);
    t.prop("Byte", class, "Physics", 0, 0);
    let mind = t.class("WillowMind", controller);
    t.prop("Object", mind, "WillowNav", 0, object);
    let nav = t.class("WillowNavigationHandle", object);
    t.prop("Byte", nav, "FlightMode", 0, 0);
    t.prop("Byte", nav, "FixMode", 0, 0);
    t.prop("Byte", nav, "ActiveSpecialNavMeshMove", 0, 0);
    let vec_s = ow_package::testkit::reflect::toy_struct(&mut t, nav, "Vector", None);
    for axis in ["X", "Y", "Z"] {
        t.prop("Float", vec_s, axis, 0, 0);
    }
    let path_params = ow_package::testkit::reflect::toy_struct(&mut t, nav, "NavMeshPathParams", None);
    t.prop("Struct", path_params, "SearchExtent", 0, vec_s);
    t.prop("Struct", nav, "CachedPathParams", 0, path_params);
    let poly_ref = ow_package::testkit::reflect::toy_struct(&mut t, nav, "GBXNavMeshPolyRef", None);
    t.prop("Object", poly_ref, "NavMesh", 0, object);
    t.prop("Int", poly_ref, "PolyIdx", 0, 0);
    t.prop("Struct", nav, "Anchor", 0, poly_ref);
    let body = t.class("BodyClassDefinition", object);
    for f in ["bCloakUseParentData", "bCloakingRequiresShields"] {
        t.prop("Bool", body, f, 0, 0);
    }
    t.prop("Object", body, "AnimationParentBody", 0, object);
    // The spawn's balance pick (note test 5): balances pointing at archetypes, all exports of this package.
    let balance = t.class("AIPawnBalanceDefinition", object);
    t.prop("Object", balance, "AIPawnArchetype", 0, object);
    let empty = |t: &ScriptToy| {
        let mut p = ints(&[0]);
        p.extend_from_slice(&t.none);
        p
    };
    let mut archetypes = Vec::new();
    for name in ["Pawn_One", "Pawn_Two", "Pawn_Unpicked"] {
        let e = empty(&t);
        archetypes.push(t.p.add_export(ai, name, e));
    }
    for (name, archetype) in [("Balance_One", 0), ("Balance_TwoA", 1), ("Balance_TwoB", 1)] {
        let mut p = ints(&[0]);
        p.extend(t.p.object_tag("AIPawnArchetype", archetypes[archetype]));
        p.extend_from_slice(&t.none);
        t.p.add_export(balance, name, p);
    }
    // Cold UnTouch actor, bad-signature UnTouch actor, and a pawn with a state-scoped CollisionChanged event
    // for SetCollision preflight regression tests.
    let cold_touch = t.class("ToyColdTouchActor", actor);
    let untouch_param = Param { type_ref: actor, ..Param::new("Object", "Other") };
    let untouch_spec = FunctionSpec::new(NATIVE, "UnTouch");
    t.function(cold_touch, "UnTouch", std::slice::from_ref(&untouch_param), None, &[], &untouch_spec, |_| None);

    let bad_touch = t.class("ToyBadTouchActor", actor);
    t.function(bad_touch, "UnTouch", &[], None, &[], &untouch_spec, |_| None);

    let mut state_payload = ints(&[0]);
    state_payload.extend_from_slice(&t.none);
    state_payload.extend_from_slice(&ints(&[0, 0, 0, 0, 0, 0, 0, 0, 0]));
    state_payload.extend_from_slice(&0u32.to_le_bytes());
    state_payload.extend_from_slice(&0xFFFFu16.to_le_bytes());
    state_payload.extend_from_slice(&0u16.to_le_bytes());
    state_payload.extend_from_slice(&ints(&[0]));
    let state_class = t.p.add_import("Core", "Class", 0, "State");
    let mut state_export = Export::new(state_class, "Busy", state_payload);
    state_export.outer = ai;
    let busy_state = t.p.add_export_with(state_export);
    let cc_spec = FunctionSpec::new(NATIVE, "CollisionChanged");
    t.function(busy_state, "CollisionChanged", &[], None, &[], &cc_spec, |_| None);

    // Second state `Idle` on WillowAIPawn with its own `CollisionChanged`, plus `BeganFalling(byte)` (only called
    // when `bNotifyBeginFalling == true`, false by default) for callback/GotoState regression tests.
    let mut idle_payload = ints(&[0]);
    idle_payload.extend_from_slice(&t.none);
    idle_payload.extend_from_slice(&ints(&[0, 0, 0, 0, 0, 0, 0, 0, 0]));
    idle_payload.extend_from_slice(&0u32.to_le_bytes());
    idle_payload.extend_from_slice(&0xFFFFu16.to_le_bytes());
    idle_payload.extend_from_slice(&0u16.to_le_bytes());
    idle_payload.extend_from_slice(&ints(&[0]));
    let mut idle_export = Export::new(state_class, "Idle", idle_payload);
    idle_export.outer = ai;
    let idle_state = t.p.add_export_with(idle_export);
    t.function(idle_state, "CollisionChanged", &[], None, &[], &cc_spec, |_| None);

    let bf_spec = FunctionSpec::new(NATIVE, "BeganFalling");
    t.function(ai, "BeganFalling", &[Param::new("Byte", "PrevPhysics")], None, &[], &bf_spec, |_| None);

    // Cold plain actor with NO `CollisionChanged` or `UnTouch` declared (starts genuinely cold).
    t.class("ToyColdPlainActor", actor);

    t.build()
}

struct Fx {
    world: World,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx() -> Fx {
    let dir = std::env::temp_dir().join(format!("ow-combat-sdp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, w) = (engine(), willow());
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", e.as_slice()), ("WillowGame.upk", w.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off)
        .with_stub_policy(StubPolicy::refuse_all());
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();
    let world = World::new(vm, BalanceState::new(snapshot), &[&crate::hit::Pack]).unwrap();
    Fx { world, dir }
}

impl Fx {
    fn vm(&mut self) -> &mut Vm {
        &mut self.world.vm
    }
    fn make(&mut self, path: &str) -> ObjRef {
        let vm = self.vm();
        let c = vm.find_class(path).unwrap();
        ow_vm::interp::instantiate_from_defaults(vm, c).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let vm = self.vm();
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap_or_else(|| panic!("no {name}"));
        *vm.space.slot_mut(o, PropAddr::scalar(p)).unwrap() = v;
    }
    fn get(&mut self, o: ObjRef, name: &str) -> Value {
        let vm = self.vm();
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    fn writes(&mut self) -> u64 {
        self.vm().space.heap.committed_writes()
    }
    /// An AI pawn in `physics` with an `SMComponent`, a class (`turret`, `class_physics`), and its archetype recorded
    /// (a second pawn, `bCollideWorld` true, its three flags equal to the pawn's).
    fn ai(&mut self, physics: u8, turret: bool, class_physics: u8) -> ObjRef {
        let pawn = self.make("WillowGame.WillowAIPawn");
        let sm = self.make("Engine.Object");
        let class = self.make("WillowGame.AIClassDefinition");
        self.set(pawn, "Physics", Value::Byte(physics));
        self.set(pawn, "SMComponent", Value::Object(Some(sm)));
        self.set(pawn, "AIClass", Value::Object(Some(class)));
        self.set(class, "bIsTurret", Value::Bool(turret));
        self.set(class, "Physics", Value::Byte(class_physics));
        let archetype = self.make("WillowGame.WillowAIPawn");
        self.set(archetype, "bCollideWorld", Value::Bool(true));
        crate::hit::with_state(self.vm(), |s| s.archetypes.insert(pawn, archetype)).unwrap();
        pawn
    }
    /// A mind (with a navigation handle in `flight`, or none) for `pawn`.
    fn mind(&mut self, pawn: ObjRef, flight: Option<u8>) {
        let mind = self.make("WillowGame.WillowMind");
        self.set(pawn, "MyWillowMind", Value::Object(Some(mind)));
        if let Some(f) = flight {
            let nav = self.make("WillowGame.WillowNavigationHandle");
            self.set(nav, "FlightMode", Value::Byte(f));
            self.set(mind, "WillowNav", Value::Object(Some(nav)));
        }
    }
    fn run(&mut self, pawn: ObjRef) -> Result<(), VmError> {
        crate::hit::pools::set_default_physics(self.vm(), pawn)
    }
    /// The refusal's text when it is a `LayerAbsent` before any write.
    fn absent(&mut self, pawn: ObjRef) -> String {
        let before = self.writes();
        let what = match self.run(pawn) {
            Err(VmError::NotYet(n)) => {
                assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}");
                n.what.to_string()
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(self.writes(), before, "nothing written");
        what
    }
}

// Tests 1 and 2: the default physics by the rule, set through `SetPhysics`, and `bCollideWorld` copied.
#[test]
fn the_default_physics_and_bcollideworld() {
    // No AIClass: falling.
    let mut x = fx();
    let pawn = x.ai(NONE, false, NONE);
    x.set(pawn, "AIClass", Value::Object(None));
    x.run(pawn).unwrap();
    assert_eq!((x.get(pawn, "Physics"), x.get(pawn, "bCollideWorld")), (Value::Byte(FALLING), Value::Bool(true)));
    // No mind: the class's Physics.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(FLYING), "the class's");
    // A handle with FlightMode 2: flying.
    let mut x = fx();
    let pawn = x.ai(NONE, false, WALKING);
    x.mind(pawn, Some(2));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(FLYING), "a flying handle");
    // The class's Physics flying, FlightMode 0: flying.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    x.mind(pawn, Some(0));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(FLYING), "a flying class");
    assert_eq!(x.get(pawn, "bCollideWorld"), Value::Bool(true));
}

// Test 1, the modes `SetPhysics` refuses: a turret (PHYS_None), the slice's case (a mind with no handle, the class
// PHYS_None, the pawn walking) and the nav-mesh cases; each refused before any write.
#[test]
fn the_modes_set_physics_refuses_are_refused_before_any_write() {
    let mut x = fx();
    let pawn = x.ai(FALLING, true, FLYING);
    assert_eq!(x.absent(pawn), BASE_TRACE, "a turret asks for PHYS_None: the base search, no collision service");
    let mut x = fx();
    let pawn = x.ai(WALKING, false, NONE);
    x.mind(pawn, None);
    assert_eq!(x.absent(pawn), BASE_TRACE, "the slice's case");
    assert_eq!(x.get(pawn, "bCollideWorld"), Value::Bool(false));
    // From NONE, WillowNav != None with FixMode != PathFix_Failed (4) needs nav-mesh geometry (LayerAbsent).
    let mut x = fx();
    let pawn = x.ai(NONE, false, WALKING);
    x.mind(pawn, Some(0));
    assert_eq!(x.absent(pawn), NAV_MESH, "a walking handle asks for PHYS_NavMeshWalking (from NONE)");
    // Already in PHYS_NavMeshWalking with zero SearchExtent: same-mode no-op (no nav-mesh needed).
    let mut x = fx();
    let pawn = x.ai(NAV_MESH_WALKING, false, WALKING);
    x.mind(pawn, Some(0));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(NAV_MESH_WALKING));
    assert_eq!(x.get(pawn, "bCollideWorld"), Value::Bool(true));
}

// Test 3: the collision copy (`Actor.SetCollision` closed in NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md §3.1).
#[test]
fn the_collision_copy() {
    // Uncloaked, equal flags: nothing (and query 2 not read: no BodyClass, which would answer false).
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(false));
    // Uncloaked, a non-bCollideActors flag differs: copied, bNetDirty set.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    x.set(pawn, "bBlockActors", Value::Bool(true));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(false), "archetype's false copied");
    assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(true));
    // Cloaked, a body class needing shields, max 50: current 0 copies, current 10 skips.
    for (current, copied) in [(0.0f32, true), (10.0, false)] {
        let mut x = fx();
        let pawn = x.ai(NONE, false, FLYING);
        let body = x.make("WillowGame.BodyClassDefinition");
        x.set(body, "bCloakingRequiresShields", Value::Bool(true));
        x.set(pawn, "BodyClass", Value::Object(Some(body)));
        x.set(pawn, "bCloaked", Value::Byte(1));
        x.set(pawn, "ShieldMaxVar", Value::Float(50.0));
        x.set(pawn, "ShieldVar", Value::Float(current));
        x.set(pawn, "bBlockActors", Value::Bool(true));
        x.run(pawn).unwrap();
        if copied {
            assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(false), "current {current}: copied");
            assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(true));
        } else {
            assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(true), "current {current}: skipped");
            assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(false));
        }
    }
    // Cloaked with the can-cloak flag clear: copied.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let body = x.make("WillowGame.BodyClassDefinition");
    x.set(pawn, "BodyClass", Value::Object(Some(body)));
    x.set(pawn, "bCloaked", Value::Byte(1));
    x.set(pawn, "bBlockActors", Value::Bool(true));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(true), "can-cloak on: skipped");
    crate::hit::with_state(x.vm(), |s| s.set_can_cloak(false)).unwrap();
    x.set(pawn, "Physics", Value::Byte(NONE));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(false), "can-cloak clear: copied");
    // bCloakUseParentData: the parent's requirement counts.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let (child, parent) = (x.make("WillowGame.BodyClassDefinition"), x.make("WillowGame.BodyClassDefinition"));
    x.set(child, "bCloakUseParentData", Value::Bool(true));
    x.set(child, "AnimationParentBody", Value::Object(Some(parent)));
    x.set(parent, "bCloakingRequiresShields", Value::Bool(true));
    x.set(pawn, "BodyClass", Value::Object(Some(child)));
    x.set(pawn, "bCloaked", Value::Byte(1));
    x.set(pawn, "ShieldMaxVar", Value::Float(50.0));
    x.set(pawn, "bBlockActors", Value::Bool(true));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(false), "the parent requires shields, none left: copied");
}

// `bCollideActors` transitions: true -> false drains Touching reciprocally; false -> true refuses write-free as LayerAbsent.
#[test]
fn set_collision_collide_actors_transitions() {
    // true -> false drains Touching reciprocally and updates flags.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let other = x.make("Engine.Actor");
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
    x.set(other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bCollideActors"), Value::Bool(false));
    assert_eq!(x.get(pawn, "Touching"), Value::array(vec![]));
    assert_eq!(x.get(other, "Touching"), Value::array(vec![]));
    assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(true));

    // false -> true refuses write-free with LayerAbsent("spatial collision").
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let arch = crate::hit::archetype_of(x.vm(), pawn).unwrap().unwrap();
    x.set(arch, "bCollideActors", Value::Bool(true));
    assert_eq!(x.absent(pawn), SPATIAL_COLLISION_ENABLE);
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(NONE), "refused before SetPhysics wrote");
}

// Test 4: missing or non-Pawn archetype is an exact no-op (NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md §3.1).
#[test]
fn missing_or_non_pawn_archetype_is_noop() {
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    crate::hit::with_state(x.vm(), |s| s.archetypes.remove(&pawn)).unwrap();
    let before = x.writes();
    x.run(pawn).unwrap();
    assert_eq!(x.writes(), before, "missing archetype writes nothing");
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(NONE));

    // Non-Pawn archetype (Engine.Actor) is also an exact no-op.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let actor = x.make("Engine.Actor");
    crate::hit::with_state(x.vm(), |s| s.archetypes.insert(pawn, actor)).unwrap();
    let before = x.writes();
    x.run(pawn).unwrap();
    assert_eq!(x.writes(), before, "non-Pawn archetype writes nothing");
}

// Non-WillowAIPawn (WillowPawn) uses archetype.Physics if != PHYS_None, else PHYS_Falling.
#[test]
fn non_ai_pawn_uses_archetype_physics_or_falling() {
    let mut x = fx();
    let pawn = x.make("WillowGame.WillowPawn");
    let sm = x.make("Engine.Object");
    x.set(pawn, "SMComponent", Value::Object(Some(sm)));
    let arch = x.make("WillowGame.WillowPawn");
    x.set(arch, "Physics", Value::Byte(FLYING));
    x.set(arch, "bCollideWorld", Value::Bool(true));
    crate::hit::with_state(x.vm(), |s| s.archetypes.insert(pawn, arch)).unwrap();
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(FLYING));
    assert_eq!(x.get(pawn, "bCollideWorld"), Value::Bool(true));

    // Archetype Physics == PHYS_None -> falls back to PHYS_Falling.
    let mut x = fx();
    let pawn = x.make("WillowGame.WillowPawn");
    let sm = x.make("Engine.Object");
    x.set(pawn, "SMComponent", Value::Object(Some(sm)));
    let arch = x.make("WillowGame.WillowPawn");
    x.set(arch, "Physics", Value::Byte(NONE));
    crate::hit::with_state(x.vm(), |s| s.archetypes.insert(pawn, arch)).unwrap();
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(FALLING));
}

// Unloaded stand-in object refuses with LayerAbsent("ow-defs"), not NotRead.
#[test]
fn unloaded_stand_in_is_layer_absent_ow_defs() {
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let c = x.vm().find_class("WillowGame.BodyClassDefinition").unwrap();
    let stand_in = x.vm().space.alloc_stand_in(c, "Lazy", ow_object::heap::Origin::Default { class: c }).unwrap();
    x.set(pawn, "BodyClass", Value::Object(Some(stand_in)));
    x.set(pawn, "bCloaked", Value::Byte(1));
    assert_eq!(x.absent(pawn), NOT_LOADED);
}

// The can-cloak natives through the VM.
#[test]
fn the_can_cloak_flag_is_read_and_written_through_the_natives() {
    let mut x = fx();
    let vm = x.vm();
    let can = vm.find_function(CAN_CLOAK).unwrap();
    let set = vm.find_function(SET_CAN_CLOAK).unwrap();
    assert_eq!(vm.call(can, None, vec![]).unwrap().ret, Value::Bool(true), "initially true");
    vm.call(set, None, vec![Value::Bool(false)]).unwrap();
    assert_eq!(vm.call(can, None, vec![]).unwrap().ret, Value::Bool(false));
}

// Test 5's harness rows: one balance pointing at the archetype is picked and logged; none, or two, is recorded as the
// step's refusal.
#[test]
fn the_balance_pick_is_by_the_archetype_pointer() {
    let mut x = fx();
    let pawn = x.make("WillowGame.WillowAIPawn");
    crate::spawn_balance::pick(x.vm(), pawn, "WillowGame", "WillowGame.Pawn_One").unwrap();
    let picked = match ow_world::spawn_balance::pending(x.vm(), pawn).unwrap() {
        Some(Ok(b)) => b,
        other => panic!("{other:?}"),
    };
    assert!(crate::hit::access::path_of(x.vm(), Some(picked)).ends_with("Balance_One"));
    let line = crate::spawn_balance::pick_line("WillowGame.Pawn_One", "Balance_One");
    assert!(x.vm().log.iter().any(|l| l == &line), "logged: {:?}", x.vm().log);
    for (archetype, why) in [("WillowGame.Pawn_Unpicked", "no AIPawnBalanceDefinition"), ("WillowGame.Pawn_Two", "2 AIPawnBalanceDefinitions")] {
        let pawn = x.make("WillowGame.WillowAIPawn");
        crate::spawn_balance::pick(x.vm(), pawn, "WillowGame", archetype).unwrap();
        match ow_world::spawn_balance::pending(x.vm(), pawn).unwrap() {
            Some(Err(text)) => assert!(text.contains(why) && text.contains(archetype), "{text}"),
            other => panic!("{archetype}: {other:?}"),
        }
    }
}

/// Review of #792, item 2: `SetPhysics`' preflight comes before the collision copy (a refused mode with a differing
/// flag stops at the base search); `FlightMode` 4 is not flying (a walking class asks for nav-mesh walking); an
/// uncloaked pawn never asks query 2 (a short stand-in `BodyClass` is not read).
#[test]
fn the_preflight_order_and_the_flight_modes() {
    let mut x = fx();
    let pawn = x.ai(WALKING, false, NONE);
    x.mind(pawn, None);
    x.set(pawn, "bBlockActors", Value::Bool(true));
    assert_eq!(x.absent(pawn), BASE_TRACE, "SetPhysics first (its base search), before the collision copy");
    let mut x = fx();
    let pawn = x.ai(NONE, false, WALKING);
    x.mind(pawn, Some(4));
    assert_eq!(x.absent(pawn), NAV_MESH, "FlightMode 4 is not flying");
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let c = x.vm().find_class("WillowGame.BodyClassDefinition").unwrap();
    let stand_in = x.vm().space.alloc_stand_in(c, "Lazy", ow_object::heap::Origin::Default { class: c }).unwrap();
    x.set(pawn, "BodyClass", Value::Object(Some(stand_in)));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(FLYING), "uncloaked: query 2 not read");
}

/// Allocate an object of `class` with layout only (class code NOT loaded).
fn cold_actor(vm: &mut Vm, class: &str) -> ObjRef {
    let (code, store) = vm.defs.code_mut();
    let key = code.find_class(store, class).unwrap();
    let c = code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key).unwrap();
    assert!(!vm.class_code_loaded(c), "{class} starts cold");
    vm.space.alloc(c, "Cold", None, ow_object::heap::Origin::Runtime).unwrap()
}

/// `SetCollision` (`bCollideActors` true -> false) preflights `UnTouch` on touching actors before any write
/// (refusing write-free if `UnTouch` is unloaded or fails `check_call`), then drains `Touching` reciprocally and
/// invokes `UnTouch` once loaded.
#[test]
fn bcollide_actors_clear_preflights_untouch_and_drains_touching_reciprocally() {
    use std::cell::RefCell;

    // 1. Cold touching actor whose class declares `UnTouch`: refuses write-free as LayerAbsent("ow-vm") with 0 loads.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let other = cold_actor(x.vm(), "WillowGame.ToyColdTouchActor");
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
    x.set(other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    let loads_before = x.vm().class_code_loads();
    let what = x.absent(pawn);
    assert!(what.contains("UnTouch"), "{what}");
    assert_eq!(x.vm().class_code_loads(), loads_before, "cold UnTouch preflight must load no class code");

    // 2. Loaded touching actor whose `UnTouch` fails `check_call` (unbound native OR wrong arity: 0 params for 1 arg):
    //    refuses write-free before any write.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let unbound = x.make("WillowGame.ToyColdTouchActor");
    let unbound_cls = x.vm().space.heap.get(unbound).unwrap().class;
    let _ = x.vm().find_method(unbound_cls, "UnTouch", None).unwrap();
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(unbound))]));
    x.set(unbound, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    let writes_before = x.writes();
    let got = x.run(pawn);
    assert!(
        matches!(&got, Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted && n.what.contains("UnTouch")),
        "unbound UnTouch must be refused by plan() check_call, got {got:?}"
    );
    assert_eq!(x.writes(), writes_before, "nothing written when UnTouch is unbound");

    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let bad = x.make("WillowGame.ToyBadTouchActor");
    let bad_cls = x.vm().space.heap.get(bad).unwrap().class;
    let bad_fn = x.vm().find_method(bad_cls, "UnTouch", None).unwrap().unwrap();
    x.vm().register_native_for(bad_fn, Rc::new(|_| Ok(Value::None))).unwrap();
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(bad))]));
    x.set(bad, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    let writes_before = x.writes();
    assert!(
        matches!(x.run(pawn), Err(VmError::Script { .. })),
        "0-param UnTouch given 1 arg must be refused by plan() check_call"
    );
    assert_eq!(x.writes(), writes_before, "nothing written when UnTouch check_call fails");

    // 3. Loaded touching actor with valid bound `UnTouch`: drains Touching reciprocally, calls UnTouch(pawn),
    //    clears bCollideActors, and sets bNetDirty = true.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let other = x.make("WillowGame.ToyColdTouchActor");
    let other_cls = x.vm().space.heap.get(other).unwrap().class;
    let seen: Rc<RefCell<Vec<(Option<ObjRef>, Value)>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    let untouch_fn = x.vm().find_method(other_cls, "UnTouch", None).unwrap().unwrap();
    x.vm()
        .register_native_for(
            untouch_fn,
            Rc::new(move |cx| {
                seen_cb.borrow_mut().push((cx.this, cx.arg(0)?.clone()));
                Ok(Value::None)
            }),
        )
        .unwrap();
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
    x.set(other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bCollideActors"), Value::Bool(false));
    assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(true));
    assert_eq!(x.get(pawn, "Touching"), Value::array(vec![]));
    assert_eq!(x.get(other, "Touching"), Value::array(vec![]));
    assert_eq!(seen.borrow().as_slice(), &[(Some(other), Value::Object(Some(pawn)))]);
}

/// `SetCollision` preflights state-scoped `CollisionChanged` events before committing writes: a cold pawn in state
/// `Busy` (which declares `CollisionChanged`) refuses write-free as `LayerAbsent("ow-vm")`, and succeeds once loaded.
#[test]
fn state_scoped_collision_changed_is_preflighted_before_writes() {
    use std::cell::Cell;

    let mut x = fx();
    let pawn = x.ai(FLYING, false, FLYING);
    x.set(pawn, "bBlockActors", Value::Bool(true));
    let busy = x.vm().space.names.intern("Busy");
    // Unframed state `Busy` (no StateMachine frame yet): find_loaded_event returns None while CodeIndex shows
    // `Busy` is declared on WillowAIPawn -> plan() refuses write-free as LayerAbsent("ow-vm") with 0 code loads.
    x.vm().space.heap.get_mut(pawn).unwrap().state = Some(busy);

    let loads_before = x.vm().class_code_loads();
    let what = x.absent(pawn);
    assert!(what.contains("CollisionChanged"), "{what}");
    assert_eq!(x.vm().class_code_loads(), loads_before, "unframed state CollisionChanged preflight loads no code");

    // Once framed & loaded via find_event and bound, the state-scoped CollisionChanged runs and flags update.
    let cc_fn = ow_vm::states::find_event(x.vm(), pawn, "CollisionChanged").unwrap().unwrap();
    let called = Rc::new(Cell::new(false));
    let called_cb = Rc::clone(&called);
    x.vm()
        .register_native_for(
            cc_fn,
            Rc::new(move |_| {
                called_cb.set(true);
                Ok(Value::None)
            }),
        )
        .unwrap();
    x.run(pawn).unwrap();
    assert!(called.get(), "state-scoped CollisionChanged must run");
    assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(false));
    assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(true));
}

/// `Actor.SetCollision` (`bCollideActors` true -> false) refuses write-free with `Missing::NotPorted`
/// (`COLLISION_COMPONENT_REFRESH`) whenever any attached component is present in `CollisionComponent`, `Components`,
/// or `AllComponents`, while flag-only changes (`bCollideActors` unchanged) still succeed with attached components.
#[test]
fn bcollide_actors_clear_with_attached_components_refuses_write_free() {
    for prop in ["CollisionComponent", "Components", "AllComponents"] {
        let mut x = fx();
        let pawn = x.ai(NONE, false, FLYING);
        let other = x.make("Engine.Actor");
        let comp = x.make("Engine.Object");
        x.set(pawn, "bCollideActors", Value::Bool(true));
        x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
        x.set(other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
        let val = if prop == "CollisionComponent" {
            Value::Object(Some(comp))
        } else {
            Value::array(vec![Value::Object(Some(comp))])
        };
        x.set(pawn, prop, val);
        let writes_before = x.writes();
        let got = x.run(pawn);
        assert!(
            matches!(
                &got,
                Err(VmError::NotYet(n))
                    if n.missing == Missing::NotPorted
                        && n.what == COLLISION_COMPONENT_REFRESH
                        && !ow_core::notyet::is_partial_writes(&n.to_string())
            ),
            "{prop}: expected write-free NotPorted ({COLLISION_COMPONENT_REFRESH}), got {got:?}"
        );
        assert_eq!(x.writes(), writes_before, "{prop}: nothing written on preflight refusal");
        assert_eq!(x.get(pawn, "Physics"), Value::Byte(NONE));
        assert_eq!(x.get(pawn, "bCollideWorld"), Value::Bool(false));
        assert_eq!(x.get(pawn, "bCollideActors"), Value::Bool(true));
        assert_eq!(x.get(pawn, "Touching"), Value::array(vec![Value::Object(Some(other))]));
        assert_eq!(x.get(other, "Touching"), Value::array(vec![Value::Object(Some(pawn))]));
        assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(false));
    }

    // Flag-only change (`bCollideActors` unchanged) with an attached component does NOT need component teardown/refresh.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let comp = x.make("Engine.Object");
    x.set(pawn, "CollisionComponent", Value::Object(Some(comp)));
    x.set(pawn, "Components", Value::array(vec![Value::Object(Some(comp))]));
    x.set(pawn, "bBlockActors", Value::Bool(true));
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "bBlockActors"), Value::Bool(false));
    assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(true));
}

/// Callbacks during `SetCollision` (`UnTouch`) can mutate attached components, switch states (changing the live
/// `CollisionChanged` handler), or re-add contacts past the 1,024-iteration drain cap:
/// 1. Component attached inside `UnTouch` refuses with `COLLISION_COMPONENT_REFRESH` + `after_partial_writes` before
///    writing `bCollideActors = false`.
/// 2. State switch inside `UnTouch` resolves `CollisionChanged` live for the new state rather than using a stale handle.
/// 3. `UnTouch` re-adding a contact past 1,024 iterations refuses with `TOUCH_DRAIN_LIMIT` + `after_partial_writes`
///    and does NOT silently write `bCollideActors = false`.
#[test]
fn set_collision_rechecks_components_live_handler_and_drain_limit_after_callbacks() {
    use std::cell::RefCell;

    // 1. UnTouch attaches a component to `pawn.Components` -> post-drain recheck refuses with after_partial_writes.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let other = x.make("WillowGame.ToyColdTouchActor");
    let comp = x.make("Engine.Object");
    let other_cls = x.vm().space.heap.get(other).unwrap().class;
    let untouch_fn = x.vm().find_method(other_cls, "UnTouch", None).unwrap().unwrap();
    x.vm()
        .register_native_for(
            untouch_fn,
            Rc::new(move |cx| {
                let p_cls = cx.vm.space.heap.get(pawn)?.class;
                let p_comps = cx.vm.space.prop(p_cls, "Components").unwrap();
                cx.vm
                    .space
                    .write(pawn, PropAddr::scalar(p_comps), Value::array(vec![Value::Object(Some(comp))]))?;
                Ok(Value::None)
            }),
        )
        .unwrap();
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
    x.set(other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    let got = x.run(pawn);
    assert!(
        matches!(
            &got,
            Err(VmError::NotYet(n))
                if n.missing == Missing::NotPorted
                    && n.what.contains(COLLISION_COMPONENT_REFRESH)
                    && ow_core::notyet::is_partial_writes(&n.to_string())
        ),
        "component attached in UnTouch must refuse with after_partial_writes, got {got:?}"
    );
    assert_eq!(x.get(pawn, "bCollideActors"), Value::Bool(true));

    // 2. Real VM GotoState('Idle') -> GotoState('Busy') inside UnTouch:
    //    initial Idle.CollisionChanged must stay uncalled while live Busy.CollisionChanged runs.
    let mut x = fx();
    ow_vm::natives_core::register(x.vm()).unwrap();
    let pawn = x.ai(NONE, false, FLYING);
    let other = x.make("WillowGame.ToyColdTouchActor");
    let other_cls = x.vm().space.heap.get(other).unwrap().class;
    let ai_cls = x.vm().space.heap.get(pawn).unwrap().class;
    let idle = x.vm().space.names.intern("Idle");
    let busy = x.vm().space.names.intern("Busy");
    let goto_fn = x.vm().find_function("Engine.Object.GotoState").unwrap();

    // Put `pawn` genuinely into state `Idle` via GotoState('Idle'), then bind the CollisionChanged native key
    // and record the exact dispatched FuncId (`idle_cc_fn` vs `busy_cc_fn`).
    x.vm().call(goto_fn, Some(pawn), vec![Value::Name(idle)]).unwrap();
    let idle_cc_fn = x.vm().find_method(ai_cls, "CollisionChanged", Some(idle)).unwrap().unwrap();
    let busy_cc_fn = x.vm().find_method(ai_cls, "CollisionChanged", Some(busy)).unwrap().unwrap();
    assert_ne!(idle_cc_fn, busy_cc_fn, "Idle and Busy must have distinct CollisionChanged FuncIds");
    assert_eq!(
        ow_vm::states::find_loaded_event(x.vm(), pawn, "CollisionChanged").unwrap(),
        Some(Some(idle_cc_fn)),
        "pawn must start on Idle.CollisionChanged, NOT Busy"
    );
    let seen_cc_fns: Rc<RefCell<Vec<ow_object::ids::FuncId>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cc_cb = Rc::clone(&seen_cc_fns);
    x.vm()
        .register_native_for(
            idle_cc_fn,
            Rc::new(move |cx| {
                seen_cc_cb.borrow_mut().push(cx.function);
                Ok(Value::None)
            }),
        )
        .unwrap();

    let untouch_fn = x.vm().find_method(other_cls, "UnTouch", None).unwrap().unwrap();
    x.vm()
        .register_native_for(
            untouch_fn,
            Rc::new(move |cx| {
                cx.vm.call(goto_fn, Some(pawn), vec![Value::Name(busy)])?;
                Ok(Value::None)
            }),
        )
        .unwrap();
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
    x.set(other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    x.run(pawn).unwrap();
    assert_eq!(
        seen_cc_fns.borrow().as_slice(),
        &[busy_cc_fn],
        "stale Idle.CollisionChanged ({idle_cc_fn:?}) must NOT run; live Busy.CollisionChanged ({busy_cc_fn:?}) must run"
    );
    assert_eq!(x.get(pawn, "bCollideActors"), Value::Bool(false));

    // 3. UnTouch re-adds `other` to `pawn.Touching` -> 1,024-iteration cap refuses with TOUCH_DRAIN_LIMIT + partial writes.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let other = x.make("WillowGame.ToyColdTouchActor");
    let other_cls = x.vm().space.heap.get(other).unwrap().class;
    let untouch_fn = x.vm().find_method(other_cls, "UnTouch", None).unwrap().unwrap();
    x.vm()
        .register_native_for(
            untouch_fn,
            Rc::new(move |cx| {
                let p_cls = cx.vm.space.heap.get(pawn)?.class;
                let p_touch = cx.vm.space.prop(p_cls, "Touching").unwrap();
                cx.vm
                    .space
                    .write(pawn, PropAddr::scalar(p_touch), Value::array(vec![Value::Object(Some(other))]))?;
                Ok(Value::None)
            }),
        )
        .unwrap();
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
    let got = x.run(pawn);
    assert!(
        matches!(
            &got,
            Err(VmError::NotYet(n))
                if n.missing == Missing::NotPorted
                    && n.what.contains(TOUCH_DRAIN_LIMIT)
                    && ow_core::notyet::is_partial_writes(&n.to_string())
        ),
        "exhausted 1024-step Touching drain must refuse with after_partial_writes, got {got:?}"
    );
    assert_eq!(x.get(pawn, "bCollideActors"), Value::Bool(true), "must not clear bCollideActors after drain cap");
}

/// 1. Unresolved `find_loaded_event` (cold class with no `CollisionChanged` declaration OR post-write unframed state
///    after `UnTouch`) refuses with `LayerAbsent("ow-vm")` and ZERO class-code loads.
/// 2. Initially matching collision flags still recheck live flags after `SetPhysics` so a `SetPhysics` callback that
///    mutates `bCollideActors` is not silently ignored.
#[test]
fn set_collision_never_loads_code_post_write_and_rechecks_after_set_physics_mutation() {
    // 1a. Cold actor whose class has NO `CollisionChanged`: plan_set_collision refuses write-free with 0 code loads.
    let mut x = fx();
    let cold_plain = cold_actor(x.vm(), "WillowGame.ToyColdPlainActor");
    let loads_before = x.vm().class_code_loads();
    let writes_before = x.writes();
    let err = plan_set_collision(x.vm(), cold_plain, false, true, false).err().unwrap();
    assert!(
        matches!(&err, VmError::NotYet(n) if n.missing == Missing::LayerAbsent("ow-vm") && !ow_core::notyet::is_partial_writes(&n.to_string())),
        "cold actor with unresolved CollisionChanged must refuse write-free, got {err:?}"
    );
    assert_eq!(x.vm().class_code_loads(), loads_before, "preflight must load 0 class code");
    assert_eq!(x.writes(), writes_before);

    // 1b. Live pawn whose `UnTouch` writes an unframed state name (`Busy`): post-write CollisionChanged lookup uses
    //     resident-only `find_loaded_event`, refusing `LayerAbsent("ow-vm")` + `after_partial_writes` with 0 loads.
    let mut x = fx();
    let pawn = x.ai(NONE, false, FLYING);
    let other = x.make("WillowGame.ToyColdTouchActor");
    let other_cls = x.vm().space.heap.get(other).unwrap().class;
    let busy = x.vm().space.names.intern("Busy");
    let untouch_fn = x.vm().find_method(other_cls, "UnTouch", None).unwrap().unwrap();
    x.vm()
        .register_native_for(
            untouch_fn,
            Rc::new(move |cx| {
                cx.vm.space.heap.get_mut(pawn)?.state = Some(busy);
                Ok(Value::None)
            }),
        )
        .unwrap();
    x.set(pawn, "bCollideActors", Value::Bool(true));
    x.set(pawn, "Touching", Value::array(vec![Value::Object(Some(other))]));
    x.set(other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    let loads_before = x.vm().class_code_loads();
    let got = x.run(pawn);
    assert!(
        matches!(
            &got,
            Err(VmError::NotYet(n))
                if n.missing == Missing::LayerAbsent("ow-vm")
                    && ow_core::notyet::is_partial_writes(&n.to_string())
        ),
        "unframed post-write CollisionChanged must refuse LayerAbsent(\"ow-vm\") with partial writes, got {got:?}"
    );
    assert_eq!(
        x.vm().class_code_loads(),
        loads_before,
        "post-write CollisionChanged dispatch must perform ZERO class-code loads"
    );

    // 2. Initially matching flags (bCollideActors == false on both pawn and archetype), but the real `SetPhysics`
    //    `BeganFalling` callback flips `pawn.bCollideActors = true`: post-SetPhysics recheck detects the live
    //    mismatch and restores `bCollideActors = false` (setting bNetDirty = true).
    let mut x = fx();
    let pawn = x.ai(NONE, false, NONE);
    x.set(pawn, "AIClass", Value::Object(None)); // no AIClass -> default physics PHYS_Falling
    x.set(pawn, "bNotifyBeginFalling", Value::Bool(true));
    let ai_cls = x.vm().space.heap.get(pawn).unwrap().class;
    let bf_fn = x.vm().find_method(ai_cls, "BeganFalling", None).unwrap().unwrap();
    x.vm()
        .register_native_for(
            bf_fn,
            Rc::new(move |cx| {
                let cls = cx.vm.space.heap.get(pawn)?.class;
                let p_col = cx.vm.space.prop(cls, "bCollideActors").unwrap();
                cx.vm.space.write(pawn, PropAddr::scalar(p_col), Value::Bool(true))?;
                Ok(Value::None)
            }),
        )
        .unwrap();
    x.run(pawn).unwrap();
    assert_eq!(x.get(pawn, "Physics"), Value::Byte(FALLING));
    assert_eq!(
        x.get(pawn, "bCollideActors"),
        Value::Bool(false),
        "post-SetPhysics recheck must restore archetype's bCollideActors even when initially matching"
    );
    assert_eq!(x.get(pawn, "bNetDirty"), Value::Bool(true));
}
