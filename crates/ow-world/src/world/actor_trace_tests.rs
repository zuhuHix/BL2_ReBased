//! Tests of `Actor.Trace` in Off (lane IMPL-ACTOR-TRACE, NATIVE_ACTOR_TRACE.md section 3.6) on invented packages with
//! the game's class and field names (AGENTS.md rule 9) and an invented collision service. Every value is invented.
//! AI-assisted (Claude Code). The binding sites (the note's test 9) are tested in `ow-skills` and `ow-combat`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::detmap::DetMap;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{CPF_OPT, CPF_OUT, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{Arg, NativeCall, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::actors::Actors;
use crate::placement::{Bounds, Mode, SpawnCollision, Sweep, Test, install_collision};

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE_FLAGS: u32 = 0x400 | 0x20000;

const KINDS: [&str; 10] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "BoolProperty",
    "FloatProperty",
    "IntProperty",
    "NameProperty",
    "ArrayProperty",
    "StructProperty",
];

/// `Core.upk` (invented): `Object` with `Vector`, `TraceHitInfo` (with the 6 cooked fields), and `ToyLookalike`,
/// a struct that is not a vector but has float X, Y and Z (review r1 of #633, item 3).
fn core() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&KINDS);
    let object = t.class("Object", 0);
    for name in ["Vector", "ToyLookalike"] {
        let s = toy_struct(&mut t, object, name, None);
        for f in ["X", "Y", "Z"] {
            t.prop("Float", s, f, 0, 0);
        }
    }
    let info = toy_struct(&mut t, object, "TraceHitInfo", None);
    t.prop("Object", info, "Material", 0, object);
    t.prop("Object", info, "PhysMaterial", 0, object);
    t.prop("Int", info, "Item", 0, 0);
    t.prop("Int", info, "LevelIndex", 0, 0);
    t.prop("Name", info, "BoneName", 0, 0);
    t.prop("Object", info, "HitComponent", 0, object);
    t.p.build()
}

/// `Engine.upk` (invented): `Actor`, `Pawn`, `Controller`, `Volume`, `BlockingVolume`, `PhysicsVolume`, `Projectile`,
/// `InterpActor`, `Terrain`, `Engine`, and `PrimitiveComponent` subclasses over `Core.upk`'s `Object` and structs.
fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&KINDS);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core, "Object");
    let vector = t.p.add_import("Core", "ScriptStruct", object, "Vector");
    let info = t.p.add_import("Core", "ScriptStruct", object, "TraceHitInfo");
    let lookalike = t.p.add_import("Core", "ScriptStruct", object, "ToyLookalike");
    let actor = t.class("Actor", object);
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Bool", actor, "bCollideActors", 0, 0);
    t.prop("Bool", actor, "bDeleteMe", 0, 0);
    t.prop("Object", actor, "Owner", 0, actor);
    t.prop("Object", actor, "CollisionComponent", 0, object);
    toy_array_of(&mut t, actor, "Components", "Object", object);
    let s = |kind: &str, name: &str, flags: u64, type_ref: i32| Param { flags, type_ref, ..Param::new(kind, name) };
    let params = [
        s("Struct", "HitLocation", CPF_OUT, vector),
        s("Struct", "HitNormal", CPF_OUT, vector),
        s("Struct", "TraceEnd", 0, vector),
        s("Struct", "TraceStart", CPF_OPT, vector),
        s("Bool", "bTraceActors", CPF_OPT, 0),
        s("Struct", "Extent", CPF_OPT, vector),
        s("Struct", "HitInfo", CPF_OPT | CPF_OUT, info),
        s("Int", "ExtraTraceFlags", CPF_OPT, 0),
        s("Bool", "bTraceBulletListeners", CPF_OPT, 0),
        s("Object", "BulletListenerSource", CPF_OPT, object),
    ];
    t.function(actor, "Trace", &params, Some(("Object", actor)), &[], &FunctionSpec::new(NATIVE_FLAGS, "Trace"), |_| None);
    let pawn = t.class("Pawn", actor);
    t.prop("Bool", pawn, "bIgnoreAllTraces", 0, 0);
    let ctrl = t.class("Controller", actor);
    t.prop("Object", ctrl, "Pawn", 0, pawn);
    let vol = t.class("Volume", actor);
    t.prop("Bool", vol, "bPawnsOnly", 0, 0);
    t.prop("Bool", vol, "bWorldGeometry", 0, 0);
    t.prop("Bool", vol, "bBlockProjectiles", 0, 0);
    t.class("BlockingVolume", vol);
    t.class("PhysicsVolume", vol);
    t.class("Projectile", actor);
    t.class("InterpActor", actor);
    t.class("Terrain", actor);
    let engine_cls = t.class("Engine", object);
    t.prop("Object", engine_cls, "DefaultPhysMaterial", 0, object);
    let primitive = t.class("PrimitiveComponent", object);
    t.prop("Object", primitive, "Owner", 0, actor);
    t.prop("Bool", primitive, "CollideActors", 0, 0);
    let filter_prim = t.class("ToyFilterPrimitive", primitive);
    t.prop("Bool", filter_prim, "BulletListener", 0, 0);
    t.prop("Bool", filter_prim, "BlockZeroExtent", 0, 0);
    t.prop("Bool", filter_prim, "BlockNonZeroExtent", 0, 0);
    // NATIVE_ACTOR_TRACE.md section 5, test 8: a primitive class declaring `CollideActors` as an int.
    let int_collide = t.class("ToyIntCollidePrimitive", primitive);
    t.prop("Int", int_collide, "CollideActors", 0, 0);
    // Review r1 of #663: a primitive class declaring `CollideActors` as a static `bool[2]`.
    let pair_collide = t.class("ToyPairCollidePrimitive", primitive);
    let mut pair = ow_package::testkit::Export::new(
        t.import("BoolProperty"),
        "CollideActors",
        ow_package::testkit::reflect::property_payload(&t.none, 2, 0, &[]),
    );
    pair.outer = pair_collide;
    t.p.add_export_with(pair);
    let light = t.class("ToyLightComponent", object);
    // A field of the look-alike's type, so the fixture knows the struct.
    t.prop("Struct", light, "ToyShape", 0, lookalike);
    t.p.build()
}

/// `WillowGame.upk` (invented): `WillowPawn`, `WillowAIPawn`, a script-only child of it, the two recorded native
/// descendants, and `WillowPlayerPawn`.
fn willow() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
    let willow_pawn = t.class("WillowPawn", pawn);
    let ai = t.class("WillowAIPawn", willow_pawn);
    t.class("ToyScriptAIPawn", ai);
    t.class("WillowAICranePawn", ai);
    t.class("DeployableTurretActor", ai);
    t.class("WillowPlayerPawn", willow_pawn);
    t.p.build()
}

/// `GD_ToyTrace.upk` (invented): `Holder`, an `Actor` export whose `CollisionComponent` names the `PrimitiveComponent`
/// export `Lazy`. Reading the loaded holder gives `Lazy` as an unloaded store handle.
fn definitions() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let primitive = t.p.add_import("Core", "Class", engine, "PrimitiveComponent");
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let mut body = ow_package::testkit::ints(&[0]);
    body.extend_from_slice(&t.none);
    let lazy = t.p.add_export(primitive, "Lazy", body);
    let mut holder = ow_package::testkit::ints(&[0]);
    holder.extend(t.p.tag("CollisionComponent", "ObjectProperty", &ow_package::testkit::ints(&[lazy])));
    holder.extend_from_slice(&t.none);
    t.p.add_export(actor, "Holder", holder);
    t.p.build()
}

/// One sweep the service was asked: its kind, extent, start and end.
type Asked = (&'static str, [f32; 3], [f32; 3], [f32; 3]);

/// An invented collision service: the level answer the test sets, the bounds it holds per primitive, and the sweeps
/// it was asked.
#[derive(Default)]
struct Toy {
    level: Cell<Option<Sweep>>,
    bounds: RefCell<DetMap<ObjRef, Bounds>>,
    asked: RefCell<Vec<Asked>>,
    /// Every primitive `actor_bounds` was asked about, in order (review r1 of #663).
    bounds_asked: RefCell<Vec<ObjRef>>,
}

impl SpawnCollision for Toy {
    fn box_test(&self, _extent: [f32; 3], _at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
        panic!("Actor.Trace asks no box test")
    }
    fn box_sweep(&self, extent: [f32; 3], start: [f32; 3], end: [f32; 3]) -> Result<Sweep, VmError> {
        self.asked.borrow_mut().push(("box", extent, start, end));
        Ok(self.level.get().unwrap_or(Sweep::Clear))
    }
    fn point_sweep(&self, start: [f32; 3], end: [f32; 3]) -> Result<Sweep, VmError> {
        self.asked.borrow_mut().push(("point", [0.0; 3], start, end));
        Ok(self.level.get().unwrap_or(Sweep::Clear))
    }
    fn actor_bounds(&self, _space: &ObjectSpace, primitive: ObjRef) -> Result<Option<Bounds>, VmError> {
        self.bounds_asked.borrow_mut().push(primitive);
        Ok(self.bounds.borrow().get(&primitive).copied())
    }
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A world with an actor list (a plain `Actor` as its `WorldInfo`) and, unless `service` is None, the collision
/// service.
fn fx(service: Option<Toy>) -> (Fx, Option<Rc<Toy>>) {
    let dir = std::env::temp_dir().join(format!("ow-world-trace-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (c, e, w, d) = (core(), engine(), willow(), definitions());
    let files: [(&str, &[u8]); 4] =
        [("Core.upk", &c), ("Engine.upk", &e), ("WillowGame.upk", &w), ("GD_ToyTrace.upk", &d)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    // The class code is loaded by the fixture, so no answer below is the first to load a class.
    for class in [
        "Core.Object",
        "Engine.Actor",
        "Engine.Pawn",
        "Engine.Controller",
        "Engine.Volume",
        "Engine.BlockingVolume",
        "Engine.PhysicsVolume",
        "Engine.Projectile",
        "Engine.InterpActor",
        "Engine.Terrain",
        "Engine.Engine",
        "Engine.PrimitiveComponent",
        "Engine.ToyFilterPrimitive",
        "Engine.ToyLightComponent",
        "WillowGame.WillowPawn",
        "WillowGame.WillowAIPawn",
        "WillowGame.ToyScriptAIPawn",
        "WillowGame.WillowAICranePawn",
        "WillowGame.DeployableTurretActor",
        "WillowGame.WillowPlayerPawn",
    ] {
        vm.find_class(class).unwrap();
    }
    let f = vm.find_function(PATH).unwrap();
    vm.register_native_for(f, Rc::new(trace)).unwrap();
    let actor = vm.find_class("Engine.Actor").unwrap();
    let info =vm.space.alloc(actor, "ToyWorldInfo", None, Origin::Runtime).unwrap();
    let list = vm.add_service(Actors::new(actor)).unwrap();
    list.borrow_mut().place_world_info(info).unwrap();
    let toy = service.map(Rc::new);
    if let Some(t) = &toy {
        install_collision(&mut vm, t.clone()).unwrap();
    }
    (Fx { vm, dir }, toy)
}

type Counters = (u64, u64, u64, usize);

impl Fx {
    fn live(&mut self, class: &str, name: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        self.vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn place(&mut self, o: ObjRef) {
        let list = crate::actors::actors_of(&self.vm).unwrap();
        list.borrow_mut().place(o).unwrap();
    }

    /// A live `Actor` placed in the level, with one primitive as its `CollisionComponent`: (actor, primitive). Both
    /// collide flags are set, so the hash would admit the primitive (NATIVE_ACTOR_TRACE.md section 5).
    fn obstacle(&mut self, class: &str, name: &str) -> (ObjRef, ObjRef) {
        self.obstacle_of(class, "Engine.PrimitiveComponent", name)
    }

    /// [`Fx::obstacle`] with a primitive of `primitive_class`.
    fn obstacle_of(&mut self, class: &str, primitive_class: &str, name: &str) -> (ObjRef, ObjRef) {
        let a = self.live(class, name);
        let p = self.live(primitive_class, &format!("{name}Mesh"));
        self.set(a, "CollisionComponent", Value::Object(Some(p)));
        self.set(a, "bCollideActors", Value::Bool(true));
        if primitive_class == "Engine.PrimitiveComponent" {
            self.set(p, "CollideActors", Value::Bool(true));
        }
        self.place(a);
        (a, p)
    }

    fn vector(&self, v: [f32; 3]) -> Value {
        self.xyz("Core.Object.Vector", v)
    }

    /// A struct of `path` with X, Y and Z set (the vector, or the look-alike).
    fn xyz(&self, path: &str, v: [f32; 3]) -> Value {
        let ty = self.vm.space.classes.struct_by_path(path).expect("a toy struct");
        let layout = self.vm.space.classes.struct_layout(ty).unwrap();
        let mut fields = vec![Value::Float(0.0); 3];
        for (k, n) in ["X", "Y", "Z"].iter().enumerate() {
            let (entry, _) = layout.field(self.vm.space.names.find(n).unwrap()).unwrap();
            fields[usize::try_from(entry).unwrap()] = Value::Float(v[k]);
        }
        Value::structure(ty, fields)
    }

    fn hit_info(&self) -> Value {
        let ty = self.vm.space.classes.struct_by_path("Core.Object.TraceHitInfo").expect("the toy TraceHitInfo");
        self.vm.space.classes.struct_layout(ty).unwrap().zero().clone()
    }

    /// A target `WillowAIPawn` at the origin, placed in the level (the source actor of link 9's trace).
    fn target(&mut self) -> ObjRef {
        let t = self.live("WillowGame.WillowAIPawn", "ToyTarget");
        let p = self.live("Engine.PrimitiveComponent", "ToyTargetCylinder");
        self.set(t, "CollisionComponent", Value::Object(Some(p)));
        self.place(t);
        t
    }

    /// Link 9's arguments (note section 2): down 200 from `start`, through actors, extent (1, 1, 1), extra flags 8.
    fn link9(&self, start: [f32; 3]) -> Vec<Value> {
        let end = [start[0], start[1], start[2] - 200.0];
        vec![
            self.vector([9.0; 3]),
            self.vector([9.0; 3]),
            self.vector(end),
            self.vector(start),
            Value::Bool(true),
            self.vector([1.0; 3]),
        ]
    }

    /// Calls `Engine.Actor.Trace` from the host on `this`; with `extra` appended to `args` as the remaining
    /// parameters in order (`HitInfo` first).
    fn call(&mut self, this: Option<ObjRef>, args: Vec<Value>) -> Result<(Value, Value, Value), VmError> {
        let f = self.vm.find_function(PATH).unwrap();
        let r = self.vm.call(f, this, args)?;
        Ok((r.ret, r.outs[0].clone(), r.outs[1].clone()))
    }

    fn counters(&self) -> Counters {
        (self.vm.space.heap.committed_writes(), self.vm.rng.draws(), (self.vm.defs.load_transitions() + self.vm.class_code_loads()), self.vm.space.names.len())
    }

    /// The call must refuse with a `NotYet` of `missing` whose text is `what`, write nothing to the outs, and leave
    /// the three counters and the name table as they were.
    fn refuses(&mut self, this: ObjRef, args: Vec<Value>, missing: Missing, what: &str) {
        let expected_record = match missing {
            Missing::NotPorted => RECORD_GAPS,
            _ => RECORD,
        };
        let before = self.counters();
        match self.call(Some(this), args) {
            Err(VmError::NotYet(n)) => {
                assert_eq!((n.missing, n.what.as_ref(), n.record), (missing, what, expected_record), "{n:?}");
            }
            other => panic!("expected NotYet {what:?}, got {other:?}"),
        }
        assert_eq!(self.counters(), before, "{what}: write-free, RNG-free, load-free, no name interned");
    }

    /// Runs the native directly with one entry per parameter, `None` for an omitted one (what script's
    /// `EmptyParmValue` gives; a host `Vm::call` cannot omit a middle argument).
    fn direct(&mut self, this: ObjRef, args: Vec<Option<Value>>) -> Result<Value, VmError> {
        let f = self.vm.find_function(PATH).unwrap();
        let args = args
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                let out = matches!(i, 0 | 1 | 6);
                match v {
                    Some(v) => Arg::new(v, out, true),
                    None => Arg::new(Value::None, out, false),
                }
            })
            .collect();
        let mut c = NativeCall::new(&mut self.vm, f, Some(this), args);
        trace(&mut c)
    }
}

fn not_ported() -> Missing {
    Missing::NotPorted
}

fn layer(name: &'static str) -> Missing {
    Missing::LayerAbsent(name)
}

/// Test 1: link 9's shape on a no-level world with no other actors: None, both outs zero.
#[test]
fn link_9_on_an_empty_world_is_a_miss_with_zero_outs() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let t = x.target();
    let zero = x.vector([0.0; 3]);
    let args = x.link9([0.0; 3]);
    let (ret, location, normal) = x.call(Some(t), args).unwrap();
    assert_eq!(ret, Value::Object(None));
    assert_eq!((location, normal), (zero.clone(), zero));
    let asked = toy.unwrap().asked.borrow().clone();
    assert_eq!(asked, vec![("box", [1.0; 3], [0.0; 3], [0.0, 0.0, -200.0])], "a box sweep from TraceStart to TraceEnd");
    // The no-level stand-in answers the same.
    let (mut x, _) = fx(None);
    install_collision(&mut x.vm, Rc::new(crate::placement::NoLevel)).unwrap();
    let t = x.target();
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None));
}

/// Test 2 (§3.3 & §3.5): a BSP level hit returns `WorldInfo` with exact `HitLocation`/`HitNormal` when all actors clear
/// the shortened segment, refuses with `NotPorted` when an obstacle meets the shortened segment or `WorldInfo` is
/// absent, and `Unsupported` refuses with `NotPorted(LEVEL_SWEEP)`.
#[test]
fn a_level_hit_is_t6_and_an_unsupported_sweep_is_named() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let wi = crate::actors::actors_of(&x.vm).unwrap().borrow().world_info().unwrap();
    toy.level.set(Some(Sweep::Hit { location: [0.0, 0.0, -100.0], normal: [0.0, 0.0, 1.0], fraction: 0.5 }));
    let args = x.link9([0.0; 3]);
    let (ret, loc, norm) = x.call(Some(t), args).unwrap();
    assert_eq!(ret, Value::Object(Some(wi)));
    assert_eq!(loc, x.vector([0.0, 0.0, -100.0]));
    assert_eq!(norm, x.vector([0.0, 0.0, 1.0]));

    // Obstacle beyond the shortened segment (z = -150..-180, whereas shortened end is around z = -105) is skipped.
    let (_, past_bsp) = x.obstacle("Engine.Actor", "PastBsp");
    toy.bounds.borrow_mut().insert(past_bsp, Bounds { min: [-5.0, -5.0, -180.0], max: [5.0, 5.0, -150.0] });
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(Some(wi)));

    // Obstacle meeting the shortened segment refuses with NotPorted(SOURCE_FILTERS).
    let (_, before_bsp) = x.obstacle("Engine.Actor", "BeforeBsp");
    toy.bounds.borrow_mut().insert(before_bsp, Bounds { min: [-5.0, -5.0, -60.0], max: [5.0, 5.0, -40.0] });
    let args = x.link9([0.0; 3]);
    let what = format!("Actor.Trace: {SOURCE_FILTERS} (the live actor primitive BeforeBsp's BeforeBspMesh)");
    x.refuses(t, args, not_ported(), &what);

    // Unsupported sweep refuses with NotPorted(LEVEL_SWEEP).
    toy.level.set(Some(Sweep::Unsupported));
    let args = x.link9([0.0; 3]);
    x.refuses(t, args, not_ported(), LEVEL_SWEEP);
}

/// The source actor's own primitive, read from its `CollisionComponent`.
fn own_primitive(x: &Fx, t: ObjRef) -> ObjRef {
    let class = x.vm.space.heap.get(t).unwrap().class;
    let p = x.vm.space.prop(class, "CollisionComponent").unwrap();
    let Value::Object(Some(own)) = x.vm.space.read(t, PropAddr::scalar(p)).unwrap().clone() else {
        panic!("the holder names a component")
    };
    own
}

/// Sets both collide flags on the source `t` and its own primitive, so that only the source exclusions keep a meeting
/// primitive of the source out of T7 (review r1 of #663: with the flags clear, the hash skip alone would give the miss).
fn collide_source(x: &mut Fx, t: ObjRef) {
    let own = own_primitive(x, t);
    x.set(t, "bCollideActors", Value::Bool(true));
    x.set(own, "CollideActors", Value::Bool(true));
}

const MEETS: Bounds = Bounds { min: [-5.0, -5.0, -150.0], max: [5.0, 5.0, -50.0] };
const FAR: Bounds = Bounds { min: [500.0, 500.0, 0.0], max: [510.0, 510.0, 10.0] };

/// Tests 3 and 4: a primitive whose bounds meet the swept box is T7, for both values of `bTraceActors` (the flag word
/// reaches the collision hash either way, so there is no false miss); the source actor's own primitive, which meets
/// the box too, never refuses.
#[test]
fn a_meeting_primitive_is_t7_and_the_source_is_left_out() {
    for trace_actors in [true, false] {
        let (mut x, toy) = fx(Some(Toy::default()));
        let toy = toy.unwrap();
        let t = x.target();
        collide_source(&mut x, t);
        let own = own_primitive(&x, t);
        toy.bounds.borrow_mut().insert(own, MEETS);
        let args = x.link9([0.0; 3]);
        assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None), "only the source's own primitive");
        assert!(!toy.bounds_asked.borrow().contains(&own), "the source's own primitive is left out before its bounds");
        // Its `Owner` naming another colliding actor: only the walk's own skip of the source actor keeps it out.
        let other = x.live("Engine.Actor", "ToyHolder");
        x.set(other, "bCollideActors", Value::Bool(true));
        x.set(own, "Owner", Value::Object(Some(other)));
        let args = x.link9([0.0; 3]);
        assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None), "the source actor's walk is skipped");
        assert!(!toy.bounds_asked.borrow().contains(&own), "still unasked");
        let (_, near) = x.obstacle("Engine.Actor", "Crate");
        toy.bounds.borrow_mut().insert(near, MEETS);
        let mut args = x.link9([0.0; 3]);
        args[4] = Value::Bool(trace_actors);
        let what = format!("Actor.Trace: {SOURCE_FILTERS} (the live actor primitive Crate's CrateMesh)");
        x.refuses(t, args, not_ported(), &what);
    }
    assert_ne!(trace_flags(false, 8) & crate::trace_filter::SWEEP_HASH_MASK, 0);
}

/// A primitive owned by the source through its `Owner` field, met in another actor's walk, is left out too; a
/// terrain's meeting primitive names the terrain handling.
#[test]
fn an_owned_primitive_is_left_out_and_a_terrain_names_its_handling() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    collide_source(&mut x, t);
    let (_, carried) = x.obstacle("Engine.Actor", "Carrier");
    x.set(carried, "Owner", Value::Object(Some(t)));
    toy.bounds.borrow_mut().insert(carried, MEETS);
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None));
    assert!(!toy.bounds_asked.borrow().contains(&carried), "a primitive the source owns is left out before its bounds");
    let (_, ground) = x.obstacle("Engine.Terrain", "Ground");
    toy.bounds.borrow_mut().insert(ground, MEETS);
    let args = x.link9([0.0; 3]);
    let what = format!("Actor.Trace: {} (the live actor primitive Ground's GroundMesh)", crate::trace_filter::TERRAIN_HANDLING);
    x.refuses(t, args, not_ported(), &what);
}

/// Test 5: a primitive with known-disjoint bounds is left out before any filter field past the two collide flags is
/// read, and a non-primitive component is skipped: the answer is the miss, and the heap
/// is untouched (a host call keeps the two outs in its result).
#[test]
fn a_disjoint_primitive_is_left_out_unread() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let (_, far) = x.obstacle("Engine.Actor", "Faraway");
    toy.bounds.borrow_mut().insert(far, FAR);
    let lamp = x.live("Engine.ToyLightComponent", "Lamp");
    let holder = x.live("Engine.Actor", "LampHolder");
    x.set(holder, "Components", Value::array(vec![Value::Object(Some(lamp)), Value::Object(None)]));
    x.place(holder);
    let before = x.counters();
    let args = x.link9([0.0; 3]);
    let (ret, location, _) = x.call(Some(t), args).unwrap();
    assert_eq!((ret, location), (Value::Object(None), x.vector([0.0; 3])));
    assert_eq!(x.counters(), before);
}

/// Test 6: missing bounds give T5; a destroyed actor is skipped.
#[test]
fn missing_bounds_are_t5() {
    let (mut x, _toy) = fx(Some(Toy::default()));
    let t = x.target();
    let (gone, _) = x.obstacle("Engine.Actor", "Gone");
    x.set(gone, "bDeleteMe", Value::Bool(true));
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None), "a destroyed actor is skipped");
    x.obstacle("Engine.Actor", "NoBounds");
    let args = x.link9([0.0; 3]);
    x.refuses(t, args, layer(BOUNDS_LAYER), NO_BOUNDS);
}

/// Test 7: the omitted defaults. `TraceStart` is the actor's `Location`, `bTraceActors` its `bCollideActors` (clear
/// here, and the walk still runs), and `Extent` zero, so the level part is a point sweep.
#[test]
fn omitted_arguments_take_the_defaults() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let at = x.vector([10.0, 20.0, 30.0]);
    x.set(t, "Location", at);
    let args = vec![x.vector([9.0; 3]), x.vector([9.0; 3]), x.vector([10.0, 20.0, -170.0])];
    assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None));
    assert_eq!(toy.asked.borrow().clone(), vec![("point", [0.0; 3], [10.0, 20.0, 30.0], [10.0, 20.0, -170.0])]);
    let (_, near) = x.obstacle("Engine.Actor", "Crate");
    toy.bounds.borrow_mut().insert(near, Bounds { min: [5.0, 15.0, -100.0], max: [15.0, 25.0, 0.0] });
    let args = vec![x.vector([9.0; 3]), x.vector([9.0; 3]), x.vector([10.0, 20.0, -170.0])];
    let what = format!("Actor.Trace: {SOURCE_FILTERS} (the live actor primitive Crate's CrateMesh)");
    x.refuses(t, args, not_ported(), &what);
}

/// The flag word (§3.1: all 12 mapped `ExtraTraceFlags` bits + unmapped bits ignored).
#[test]
fn the_flag_word_follows_the_note() {
    use crate::trace_filter::*;
    assert_eq!(trace_flags(false, 0), SWEEP);
    assert_eq!(trace_flags(false, EXTRA_NO_MOVERS), SWEEP & !MOVERS);
    let actors = PAWNS | MOVERS | LEVEL_BSP | VOLUMES | OTHER_ACTORS | WORLD_GEOMETRY | TERRAIN;
    assert_eq!(trace_flags(true, 0), actors | PROJ_TARGETS);
    assert_eq!(trace_flags(true, EXTRA_BLOCKING), actors | BLOCKING_ONLY);
    assert_eq!(trace_flags(true, EXTRA_NO_MOVERS | EXTRA_BLOCKING), (actors & !MOVERS) | BLOCKING_ONLY);
    // Unmapped bits (e.g. 16, 32, 64, 128, 256, 4096) are ignored.
    assert_eq!(trace_flags(true, 16 | 32 | 64 | 128 | 256 | 4096), actors | PROJ_TARGETS);
    // All 10 remaining mapped bits set their exact world flag words.
    assert_eq!(trace_flags(false, EXTRA_COMPLEX_COLLISION), SWEEP | TRACE_COMPLEX_COLLISION);
    assert_eq!(trace_flags(false, EXTRA_PHYSICS_VOLUMES), SWEEP | TRACE_PHYSICS_VOLUMES);
    assert_eq!(trace_flags(false, EXTRA_WILLOW_SKIP_CYLINDER), SWEEP | TRACE_WILLOW_SKIP_CYLINDER);
    assert_eq!(trace_flags(false, EXTRA_FLAG_16384), SWEEP | TRACE_FLAG_33554432);
    assert_eq!(trace_flags(false, EXTRA_FLAG_32768), SWEEP | TRACE_FLAG_536870912);
    assert_eq!(trace_flags(false, EXTRA_FLAG_65536), SWEEP | TRACE_FLAG_268435456);
    assert_eq!(trace_flags(false, EXTRA_BULLET_LISTENERS), SWEEP | TRACE_BULLET_LISTENERS);
    assert_eq!(trace_flags(false, EXTRA_FLAG_262144), SWEEP | TRACE_FLAG_8388608);
    assert_eq!(trace_flags(false, EXTRA_FLAG_524288), SWEEP | TRACE_FLAG_4194304);
    assert_eq!(trace_flags(false, EXTRA_FLAG_1048576), SWEEP | TRACE_FLAG_16777216);
}

/// Test 8: no receiver, T1, a malformed argument, T2 (each option), T3 (full Actor hierarchy + Controller -> Pawn),
/// and T4, each before any write, with the counters and the name table unchanged.
#[test]
fn the_preflight_refusals_are_write_free_and_in_order() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let args = x.link9([0.0; 3]);
    assert!(matches!(x.call(None, args), Err(VmError::Script { .. })), "no receiver");
    let ai = x.vm.find_class(SOURCE_CLASS).unwrap();
    let stand_in = x.vm.space.alloc_stand_in(ai, "ToyStandIn", Origin::Resource { package: 0, index: -1 }).unwrap();
    let args = x.link9([0.0; 3]);
    x.refuses(stand_in, args, not_ported(), "Actor.Trace: the actor ToyStandIn is not loaded (a load is a write)");
    let mut args = x.link9([0.0; 3]);
    args[2] = Value::Float(1.0);
    let before = x.counters();
    assert!(matches!(x.call(Some(t), args), Err(VmError::Script { .. })), "TraceEnd is not a vector");
    assert_eq!(x.counters(), before);
    // T2: HitInfo without EngineObject, unported mapped ExtraTraceFlags, and bTraceBulletListeners / bit 131072
    // refuse with NotPorted write-free.
    let refused_actor = x.live("Engine.Actor", "ToyRefused");
    let info = x.hit_info();
    let cases: [(usize, Value, &str); 4] = [
        (6, info, "a HitInfo argument without EngineObject.DefaultPhysMaterial"),
        (7, Value::Int((EXTRA_BLOCKING | EXTRA_PHYSICS_VOLUMES) as i32), "ExtraTraceFlags 10 (mapped bit mask 2)"),
        (7, Value::Int(EXTRA_BULLET_LISTENERS as i32), "bTraceBulletListeners / NotifyBulletListeners"),
        (8, Value::Bool(true), "bTraceBulletListeners / NotifyBulletListeners"),
    ];
    for (at, v, option) in cases {
        let mut args: Vec<Option<Value>> = x.link9([0.0; 3]).into_iter().map(Some).collect();
        args.resize(10, None);
        args[at] = Some(v);
        let before = x.counters();
        match x.direct(refused_actor, args) {
            Err(VmError::NotYet(n)) => {
                let what = format!("Actor.Trace: {option} (not ported)");
                assert_eq!((n.missing, n.what.as_ref(), n.record), (Missing::NotPorted, what.as_str(), RECORD_GAPS));
            }
            other => panic!("{option}: {other:?}"),
        }
        assert_eq!(x.counters(), before, "{option}");
    }
    // Bit 8, bit 4, unmapped bits (e.g. 16 | 64), and BulletListenerSource (even non-null/unloaded!) with
    // bTraceBulletListeners == false and bit 131072 clear are all accepted cleanly.
    let mut args: Vec<Option<Value>> = x.link9([0.0; 3]).into_iter().map(Some).collect();
    args.extend([
        None,
        Some(Value::Int((EXTRA_BLOCKING | EXTRA_NO_MOVERS | 16 | 64) as i32)),
        Some(Value::Bool(false)),
        Some(Value::Object(Some(stand_in))),
    ]);
    assert_eq!(x.direct(t, args).unwrap(), Value::Object(None));
    // T3 (§3.2): all Actor subclasses trace as `this` (no narrow WillowAIPawn allowlist).
    toy.bounds.borrow_mut().insert(own_primitive(&x, t), FAR);
    for class in [
        "WillowGame.WillowPlayerPawn",
        "WillowGame.WillowAICranePawn",
        "WillowGame.DeployableTurretActor",
        "Engine.Actor",
        "WillowGame.ToyScriptAIPawn",
    ] {
        let o = x.live(class, "ToySource");
        let args = x.link9([0.0; 3]);
        assert_eq!(x.call(Some(o), args).unwrap().0, Value::Object(None), "{class} traces as this");
    }
    // T3 non-Actor / engine-native stand-in class not reaching Engine.Actor -> NotPorted.
    let obj_cls = x.vm.find_class("Core.Object").unwrap();
    let non_actor_cls = x.vm.space.classes.define("Test.NativeOnlyThing", Some(obj_cls), vec![]).unwrap();
    x.vm.space.classes.mark_native(non_actor_cls).unwrap();
    let non_actor = x.vm.space.alloc(non_actor_cls, "ToyNonActor", None, Origin::Runtime).unwrap();
    let args = x.link9([0.0; 3]);
    x.refuses(
        non_actor,
        args,
        not_ported(),
        "Actor.Trace: the trace source of Test.NativeOnlyThing (class chain does not reach Engine.Actor)",
    );
    // An unloaded WillowPlayerPawn still refuses at T1 (NotPorted, host residency).
    let player_cls = x.vm.find_class(PLAYER_SOURCE_CLASS).unwrap();
    let unloaded_player = x.vm.space.alloc_stand_in(player_cls, "ToyUnloadedPlayer", Origin::Resource { package: 0, index: -1 }).unwrap();
    let args = x.link9([0.0; 3]);
    x.refuses(
        unloaded_player,
        args,
        not_ported(),
        "Actor.Trace: the actor ToyUnloadedPlayer is not loaded (a load is a write)",
    );
    // T4: no collision service.
    let (mut y, _) = fx(None);
    let t2 = y.target();
    let args = y.link9([0.0; 3]);
    y.refuses(t2, args, layer(COLLISION_LAYER), NO_COLLISION);
}

/// Test 8, continued: an unresident candidate and an unresident owner each refuse, nothing loaded. The candidate is
/// a genuine unloaded store handle (the loaded holder's `CollisionComponent`).
#[test]
fn unresident_candidates_and_owners_refuse_without_a_load() {
    let (mut x, _toy) = fx(Some(Toy::default()));
    let t = x.target();
    let path = ow_core::ObjectPath::parse("GD_ToyTrace.Holder").unwrap();
    let holder = x.vm.defs.find(&mut x.vm.space, &path).unwrap().unwrap();
    let lazy = own_primitive(&x, holder);
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "a genuinely unloaded handle");
    x.place(holder);
    let args = x.link9([0.0; 3]);
    x.refuses(t, args, not_ported(), "Actor.Trace: the component Lazy is not loaded (a load is a write)");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "still unloaded");
    let (mut x, _toy) = fx(Some(Toy::default()));
    let t = x.target();
    let actor = x.vm.find_class("Engine.Actor").unwrap();
    let ghost = x.vm.space.alloc_stand_in(actor, "ToyGhost", Origin::Resource { package: 0, index: -1 }).unwrap();
    let (_, part) = x.obstacle("Engine.Actor", "Haunted");
    x.set(part, "Owner", Value::Object(Some(ghost)));
    let args = x.link9([0.0; 3]);
    x.refuses(t, args, not_ported(), "Actor.Trace: the actor ToyGhost is not loaded (a load is a write)");
}


impl Fx {
    /// Runs the native directly with the given arguments (an alias or a wrong `out` mark the host call cannot build).
    fn direct_args(&mut self, this: ObjRef, args: Vec<Arg>) -> Result<Value, VmError> {
        let f = self.vm.find_function(PATH).unwrap();
        let mut c = NativeCall::new(&mut self.vm, f, Some(this), args);
        trace(&mut c)
    }

    fn location_of(&self, o: ObjRef) -> (PropAddr, Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let at = PropAddr::scalar(self.vm.space.prop(class, "Location").unwrap());
        (at, self.vm.space.read(o, at).unwrap().clone())
    }
}

/// Review r1 of #633, item 1: both outs and their alias writes are checked before either is written. A HitLocation
/// aliasing a property with a HitNormal not marked out refuses with the property and the counters unchanged; with
/// both outs aliasing properties, both properties are zeroed.
#[test]
fn an_out_alias_is_not_written_when_the_other_out_is_refused() {
    let (mut x, _toy) = fx(Some(Toy::default()));
    let t = x.target();
    let witness = x.live("Engine.Actor", "ToyWitness");
    let seven = x.vector([7.0; 3]);
    x.set(witness, "Location", seven.clone());
    let (at, _) = x.location_of(witness);
    let mut args = x.link9([0.0; 3]);
    let normal = args.remove(1);
    let location = args.remove(0);
    let mut given = vec![Arg::aliasing_property(witness, at, location.clone()), Arg::new(normal.clone(), false, true)];
    given.extend(args.iter().cloned().map(|v| Arg::new(v, false, true)));
    let before = x.counters();
    match x.direct_args(t, given) {
        Err(VmError::BadArgument { index, .. }) => assert_eq!(index, 1),
        other => panic!("expected the HitNormal refusal, got {other:?}"),
    }
    assert_eq!(x.location_of(witness).1, seven, "the HitLocation alias was not written");
    assert_eq!(x.counters(), before, "write-free, RNG-free, load-free, no name interned");
    // Both outs alias properties: the clear sweep zeroes both.
    let other = x.live("Engine.Actor", "ToyOtherWitness");
    x.set(other, "Location", seven.clone());
    let (other_at, _) = x.location_of(other);
    let mut given = vec![Arg::aliasing_property(witness, at, location), Arg::aliasing_property(other, other_at, normal)];
    given.extend(args.into_iter().map(|v| Arg::new(v, false, true)));
    assert_eq!(x.direct_args(t, given).unwrap(), Value::Object(None));
    let zero = x.vector([0.0; 3]);
    assert_eq!((x.location_of(witness).1, x.location_of(other).1), (zero.clone(), zero.clone()));
    // Review r2 of #633: both outs aliasing one place. The first write cannot invalidate the second's destination
    // (a vector changes no array or reference), so both checks hold through both writes.
    x.set(witness, "Location", seven.clone());
    let mut args = x.link9([0.0; 3]);
    let normal = args.remove(1);
    let location = args.remove(0);
    let mut given = vec![Arg::aliasing_property(witness, at, location), Arg::aliasing_property(witness, at, normal)];
    given.extend(args.into_iter().map(|v| Arg::new(v, false, true)));
    assert_eq!(x.direct_args(t, given).unwrap(), Value::Object(None));
    assert_eq!(x.location_of(witness).1, zero);
}

/// Review r1 of #633, item 2: a non-finite endpoint or extent, or a negative extent, refuses before the service is
/// asked; a primitive's non-finite or inverted bounds refuse instead of proving a miss.
#[test]
fn bad_query_values_and_unsound_bounds_refuse() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let cases: [(usize, [f32; 3]); 5] = [
        (3, [f32::NAN, 0.0, 0.0]),
        (2, [0.0, f32::INFINITY, -200.0]),
        (5, [1.0, f32::NAN, 1.0]),
        (5, [1.0, 1.0, f32::NEG_INFINITY]),
        (5, [1.0, -1.0, 1.0]),
    ];
    for (at, v) in cases {
        let mut args = x.link9([0.0; 3]);
        args[at] = x.vector(v);
        x.refuses(t, args, not_ported(), BAD_QUERY);
    }
    assert!(toy.asked.borrow().is_empty(), "no sweep was asked");
    let (_, odd) = x.obstacle("Engine.Actor", "Odd");
    for bounds in [
        Bounds { min: [f32::NAN, -5.0, -150.0], max: [5.0, 5.0, -50.0] },
        Bounds { min: [-5.0, -5.0, -150.0], max: [5.0, f32::INFINITY, -50.0] },
        Bounds { min: [600.0, -5.0, -150.0], max: [500.0, 5.0, -50.0] },
    ] {
        toy.bounds.borrow_mut().insert(odd, bounds);
        let args = x.link9([0.0; 3]);
        x.refuses(t, args, not_ported(), BAD_BOUNDS);
    }
}

/// Review r1 of #633, item 3: a struct with float X, Y and Z that is not `Core.Object.Vector` is a script error at
/// argument validation, for TraceEnd, TraceStart and both outs.
#[test]
fn a_vector_look_alike_is_a_script_error() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    for at in [2, 3, 0, 1] {
        let mut args = x.link9([0.0; 3]);
        args[at] = x.xyz("Core.Object.ToyLookalike", [1.0; 3]);
        let before = x.counters();
        match x.call(Some(t), args) {
            Err(VmError::Script { .. }) => {}
            other => panic!("argument {at}: expected a script error, got {other:?}"),
        }
        assert_eq!(x.counters(), before, "argument {at}");
    }
    assert!(toy.asked.borrow().is_empty(), "refused at argument validation, before the service");
}

/// NATIVE_ACTOR_TRACE.md section 5, tests 1 and 2: a primitive the collision hash cannot admit is left out before its
/// bounds are asked. With no bounds in the service it would be T5; instead the trace is a miss, and nothing is written,
/// loaded, drawn or interned. Test 1: the primitive's `CollideActors` clear. Test 2: the owner's `bCollideActors` clear
/// and the primitive's set.
#[test]
fn a_primitive_the_hash_cannot_admit_is_left_out_before_its_bounds() {
    for (primitive_flag, owner_flag) in [(false, true), (true, false), (false, false)] {
        let (mut x, toy) = fx(Some(Toy::default()));
        let toy = toy.unwrap();
        let t = x.target();
        let (a, p) = x.obstacle("Engine.Actor", "NoBounds");
        x.set(p, "CollideActors", Value::Bool(primitive_flag));
        x.set(a, "bCollideActors", Value::Bool(owner_flag));
        let before = x.counters();
        let args = x.link9([0.0; 3]);
        let (ret, location, _) = x.call(Some(t), args).unwrap();
        assert_eq!((ret, location), (Value::Object(None), x.vector([0.0; 3])), "({primitive_flag}, {owner_flag})");
        assert_eq!(x.counters(), before, "({primitive_flag}, {owner_flag})");
        assert!(!toy.bounds_asked.borrow().contains(&p), "({primitive_flag}, {owner_flag}): its bounds never asked");
    }
}

/// NATIVE_ACTOR_TRACE.md section 5, tests 6 and 7: with both flags set, missing bounds are T5 and meeting bounds
/// T7, as before.
#[test]
fn an_admissible_primitive_keeps_t5_and_t7() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let (_, p) = x.obstacle("Engine.Actor", "Crate");
    let args = x.link9([0.0; 3]);
    x.refuses(t, args, layer(BOUNDS_LAYER), NO_BOUNDS);
    toy.bounds.borrow_mut().insert(p, MEETS);
    let args = x.link9([0.0; 3]);
    let what = format!("Actor.Trace: {SOURCE_FILTERS} (the live actor primitive Crate's CrateMesh)");
    x.refuses(t, args, not_ported(), &what);
}

/// NATIVE_ACTOR_TRACE.md section 5, test 8: a primitive class declaring `CollideActors` as an int, or as a static
/// `bool[2]`, is a `VmError::Script` naming the class, with nothing written, loaded, drawn or interned.
#[test]
fn a_collide_flag_of_another_kind_is_a_script_error() {
    // An int, and (review r1 of #663) a static `bool[2]`.
    for class in ["ToyIntCollidePrimitive", "ToyPairCollidePrimitive"] {
        let (mut x, toy) = fx(Some(Toy::default()));
        let toy = toy.unwrap();
        let t = x.target();
        let (_, p) = x.obstacle_of("Engine.Actor", &format!("Engine.{class}"), "Odd");
        toy.bounds.borrow_mut().insert(p, MEETS);
        let before = x.counters();
        let args = x.link9([0.0; 3]);
        match x.call(Some(t), args) {
            Err(VmError::Script { message, .. }) => {
                assert!(message.contains(class) && message.contains("CollideActors"), "{message}")
            }
            other => panic!("{class}: expected a script error, got {other:?}"),
        }
        assert_eq!(x.counters(), before, "{class}");
        assert!(toy.bounds_asked.borrow().is_empty(), "{class}: refused before its bounds");
    }
}

/// NATIVE_ACTOR_TRACE.md section 5, tests 3 and 5 (#659 r1): a primitive with the collide flags clear whose bounds
/// meet the swept box is still a miss (its bounds are never asked); a terrain's primitive with both flags clear is not
/// skipped, so its meeting bounds name the terrain handling (T7).
#[test]
fn a_clear_flag_wins_over_meeting_bounds_but_not_for_terrain() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let (a, p) = x.obstacle("Engine.Actor", "Quiet");
    x.set(p, "CollideActors", Value::Bool(false));
    x.set(a, "bCollideActors", Value::Bool(false));
    toy.bounds.borrow_mut().insert(p, MEETS);
    let before = x.counters();
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None), "meeting bounds, flags clear: a miss");
    assert_eq!(x.counters(), before);
    assert!(!toy.bounds_asked.borrow().contains(&p), "a clear flag: its bounds never asked");
    // Each flag clear on its own, with meeting bounds: a miss too, the bounds still unasked.
    for (primitive_flag, owner_flag) in [(false, true), (true, false)] {
        x.set(p, "CollideActors", Value::Bool(primitive_flag));
        x.set(a, "bCollideActors", Value::Bool(owner_flag));
        let args = x.link9([0.0; 3]);
        assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None), "({primitive_flag}, {owner_flag})");
        assert!(!toy.bounds_asked.borrow().contains(&p), "({primitive_flag}, {owner_flag}): its bounds never asked");
    }
    let (ground, gp) = x.obstacle("Engine.Terrain", "Ground");
    x.set(gp, "CollideActors", Value::Bool(false));
    x.set(ground, "bCollideActors", Value::Bool(false));
    toy.bounds.borrow_mut().insert(gp, MEETS);
    let args = x.link9([0.0; 3]);
    let what = format!(
        "Actor.Trace: {} (the live actor primitive Ground's GroundMesh)",
        crate::trace_filter::TERRAIN_HANDLING
    );
    x.refuses(t, args, not_ported(), &what);
    assert!(toy.bounds_asked.borrow().contains(&gp), "a terrain's primitive goes on to its bounds");
    assert!(!toy.bounds_asked.borrow().contains(&p), "the skipped primitive's bounds were still never asked");
}

/// NATIVE_ACTOR_TRACE.md section 5, test 4, order (b): a primitive with `CollideActors` clear whose owner is an
/// unresident stand-in is T1 naming the owner, so residency comes before the skip, and nothing is loaded.
#[test]
fn residency_comes_before_the_skip() {
    let (mut x, _toy) = fx(Some(Toy::default()));
    let t = x.target();
    let actor = x.vm.find_class("Engine.Actor").unwrap();
    let ghost = x.vm.space.alloc_stand_in(actor, "ToyGhost", Origin::Resource { package: 0, index: -1 }).unwrap();
    let (_, part) = x.obstacle("Engine.Actor", "Faded");
    x.set(part, "CollideActors", Value::Bool(false));
    x.set(part, "Owner", Value::Object(Some(ghost)));
    let args = x.link9([0.0; 3]);
    x.refuses(t, args, not_ported(), "Actor.Trace: the actor ToyGhost is not loaded (a load is a write)");
}

/// Lane LIVE-COLLISION-STANDIN: a live actor's component whose class runs through an engine-native stand-in is not
/// skipped as a non-primitive. Sound bounds that miss the swept box leave it out (the miss); bounds that meet it, or
/// none, are `NotRead` naming it, write-free.
#[test]
fn a_live_stand_in_component_is_ruled_out_only_by_its_bounds() {
    for bounds in [Some(FAR), Some(MEETS), None] {
        let (mut x, toy) = fx(Some(Toy::default()));
        let toy = toy.unwrap();
        let t = x.target();
        let mut root = x.vm.find_class("Engine.PrimitiveComponent").unwrap();
        while let Some(up) = x.vm.space.classes.get_layout(root).and_then(|l| l.super_class()) {
            root = up;
        }
        let native = x.vm.space.classes.define("Test.NativeOnlyComponent", Some(root), vec![]).unwrap();
        x.vm.space.classes.mark_native(native).unwrap();
        let part = x.vm.space.alloc_stand_in(native, "NativePart", Origin::Resource { package: 0, index: -1 }).unwrap();
        let holder = x.live("Engine.Actor", "Holder");
        x.set(holder, "CollisionComponent", Value::Object(Some(part)));
        x.place(holder);
        if let Some(b) = bounds {
            toy.bounds.borrow_mut().insert(part, b);
        }
        let args = x.link9([0.0; 3]);
        if bounds == Some(FAR) {
            let before = x.counters();
            assert_eq!(x.call(Some(t), args).unwrap().0, Value::Object(None), "disjoint bounds: the miss");
            assert_eq!(x.counters(), before);
        } else {
            let what = format!(
                "Actor.Trace: {} Test.NativeOnlyComponent, so whether it is a primitive is not known (the live actor \
                 component Holder's NativePart)",
                crate::trace_filter::STAND_IN_PART
            );
            x.refuses(t, args, not_ported(), &what);
        }
    }
}

/// Review r1 of #683: with no `Engine.PrimitiveComponent` in the class table, `Actor.Trace`'s walk still runs: a live
/// actor's stand-in part whose bounds meet the swept box is `NotRead`, and disjoint bounds give the miss.
#[test]
fn with_no_primitive_class_the_trace_walk_still_refuses_a_stand_in_part() {
    use ow_object::layout::{PropKind, PropertyDecl};
    for (bounds, refused) in [(MEETS, true), (FAR, false)] {
        let mut s = ObjectSpace::new();
        let object = s.classes.define("Core.Object", None, vec![]).unwrap();
        let obj = PropKind::Object { class: object };
        let decls = vec![
            PropertyDecl::new(s.names.intern("CollisionComponent"), obj.clone()),
            PropertyDecl::new(s.names.intern("Components"), PropKind::Array(Box::new(obj))),
        ];
        let actor_class = s.classes.define("Engine.Actor", Some(object), decls).unwrap();
        let native = s.classes.define("Test.NativeOnlyComponent", Some(object), vec![]).unwrap();
        s.classes.mark_native(native).unwrap();
        let mut vm = Vm::new(s, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        assert!(vm.space.classes.by_path("Engine.PrimitiveComponent").is_none());
        let actors = vm.add_service(Actors::new(actor_class)).unwrap();
        let world_info = vm.space.alloc(actor_class, "WorldInfo", None, Origin::Runtime).unwrap();
        let source = vm.space.alloc(actor_class, "Source", None, Origin::Runtime).unwrap();
        let holder = vm.space.alloc(actor_class, "Holder", None, Origin::Runtime).unwrap();
        let part = vm.space.alloc_stand_in(native, "NativePart", Origin::Resource { package: 0, index: -1 }).unwrap();
        let p = vm.space.prop(actor_class, "CollisionComponent").unwrap();
        vm.space.write(holder, PropAddr::scalar(p), Value::Object(Some(part))).unwrap();
        actors.borrow_mut().place_world_info(world_info).unwrap();
        actors.borrow_mut().place(source).unwrap();
        actors.borrow_mut().place(holder).unwrap();
        let toy = Rc::new(Toy::default());
        toy.bounds.borrow_mut().insert(part, bounds);
        install_collision(&mut vm, toy).unwrap();
        let q = Query {
            start: [0.0, 0.0, -100.0],
            end: [0.0, 0.0, -100.0],
            extent: [1.0; 3],
            trace_actors: true,
            flags: trace_flags(true, 0),
            has_hit_info: false,
        };
        let got = answer(&vm, source, &q);
        if refused {
            let Err(VmError::NotYet(n)) = got else { panic!("{got:?}") };
            assert_eq!((n.missing, n.record), (Missing::NotPorted, RECORD_GAPS));
            assert!(n.what.contains(crate::trace_filter::STAND_IN_PART), "{}", n.what);
        } else {
            assert!(matches!(got.unwrap(), TraceAnswer::Miss));
        }
    }
}

/// §3.2 (`Actor.GetAController`): `Controller` with resident `Pawn` traces as `Pawn` (ignoring its pawn's colliding
/// primitive), with `Pawn == None` traces as `this`, and with an unloaded `Pawn` refuses with `NotPorted`.
#[test]
fn controller_traces_as_its_pawn_when_possessed() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let pawn = x.target();
    collide_source(&mut x, pawn);
    let pawn_prim = own_primitive(&x, pawn);
    toy.bounds.borrow_mut().insert(pawn_prim, MEETS);

    let ctrl = x.live("Engine.Controller", "ToyController");
    x.place(ctrl);
    // Unpossessed controller traces as `this`, so `pawn`'s meeting primitive is NOT skipped.
    let args = x.link9([0.0; 3]);
    let what = format!("Actor.Trace: {SOURCE_FILTERS} (the live actor primitive ToyTarget's ToyTargetCylinder)");
    x.refuses(ctrl, args, not_ported(), &what);

    // Possessed controller substitutes `Pawn` as SourceActor, skipping `pawn`'s meeting primitive cleanly!
    x.set(ctrl, "Pawn", Value::Object(Some(pawn)));
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(ctrl), args).unwrap().0, Value::Object(None));

    // Unloaded Pawn on Controller refuses with NotPorted write-free.
    let pawn_cls = x.vm.find_class("Engine.Pawn").unwrap();
    let cold_pawn = x.vm.space.alloc_stand_in(pawn_cls, "ColdPawn", Origin::Resource { package: 0, index: -1 }).unwrap();
    x.set(ctrl, "Pawn", Value::Object(Some(cold_pawn)));
    let args = x.link9([0.0; 3]);
    x.refuses(ctrl, args, not_ported(), "Actor.Trace: the actor ColdPawn is not loaded (a load is a write)");
}

/// §3.1 (`HitInfo`): on a miss with `EngineObject` installed, populates all 6 `TraceHitInfo` fields (`Item = -1`,
/// `LevelIndex = -1`, `PhysMaterial = GEngine.DefaultPhysMaterial`, `Material = None`, `BoneName = None`,
/// `HitComponent = None`); on a BSP hit, refuses with `NotPorted` write-free.
#[test]
fn hit_info_miss_populates_default_phys_material_and_bsp_hit_refuses() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();
    let engine = x.live("Engine.Engine", "ToyEngine");
    let phys_mat = x.live("Core.Object", "ToyDefaultPhysMat");
    x.set(engine, "DefaultPhysMaterial", Value::Object(Some(phys_mat)));
    x.vm.add_service(EngineObject(engine)).unwrap();

    let mut args = x.link9([0.0; 3]);
    args.push(x.hit_info());
    let f = x.vm.find_function(PATH).unwrap();
    let r = x.vm.call(f, Some(t), args).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    let info = r.outs[6].as_struct().unwrap();
    let layout = x.vm.space.classes.struct_layout(info.ty).unwrap();
    let field = |name: &str| {
        let (idx, _) = layout.field(x.vm.space.names.find(name).unwrap()).unwrap();
        info.fields[idx as usize].clone()
    };
    let none_name = x.vm.space.names.find("None").unwrap();
    assert_eq!(field("Material"), Value::Object(None));
    assert_eq!(field("PhysMaterial"), Value::Object(Some(phys_mat)));
    assert_eq!(field("Item"), Value::Int(-1));
    assert_eq!(field("LevelIndex"), Value::Int(-1));
    assert_eq!(field("BoneName"), Value::Name(none_name));
    assert_eq!(field("HitComponent"), Value::Object(None));

    // On a BSP hit with HitInfo supplied, refuses with NotPorted write-free.
    toy.level.set(Some(Sweep::Hit { location: [0.0, 0.0, -100.0], normal: [0.0, 0.0, 1.0], fraction: 0.5 }));
    let mut args = x.link9([0.0; 3]);
    args.push(x.hit_info());
    x.refuses(t, args, not_ported(), "Actor.Trace: a HitInfo argument on a BSP hit (surface material resolution) (not ported)");
}

/// §3.4 (`T7` filters): bidirectional `Owner` chain exclusion, `Volume.bPawnsOnly`, `Volume.bBlockProjectiles`,
/// `Pawn.bIgnoreAllTraces`, `ExtraTraceFlags` bit `4` (`EXTRA_NO_MOVERS`), primitive `BulletListener` /
/// `BlockNonZeroExtent`, and `Terrain` bit `8192`.
#[test]
fn source_aware_filters_prove_misses_and_terrain_respects_bit_8192() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let pawn_src = x.target();

    // 1. Bidirectional Owner-chain exclusion: source owned by obstacle AND obstacle owned by source.
    let (parent_obs, parent_prim) = x.obstacle("Engine.Actor", "OwnerParent");
    toy.bounds.borrow_mut().insert(parent_prim, MEETS);
    x.set(pawn_src, "Owner", Value::Object(Some(parent_obs)));
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(pawn_src), args).unwrap().0, Value::Object(None), "source's Owner chain excludes parent");
    x.set(pawn_src, "Owner", Value::Object(None));
    x.set(parent_obs, "Owner", Value::Object(Some(pawn_src)));
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(pawn_src), args).unwrap().0, Value::Object(None), "obstacle's Owner chain excludes child");
    x.set(parent_obs, "bCollideActors", Value::Bool(false));

    // 2. Volume.bPawnsOnly: skipped for non-Pawn source, refuses NotPorted for Pawn source.
    let (vol, vol_prim) = x.obstacle("Engine.Volume", "PawnOnlyVol");
    x.set(vol, "bPawnsOnly", Value::Bool(true));
    toy.bounds.borrow_mut().insert(vol_prim, MEETS);
    let plain_actor = x.live("Engine.Actor", "PlainActor");
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(plain_actor), args).unwrap().0, Value::Object(None), "non-Pawn skips bPawnsOnly volume");
    let args = x.link9([0.0; 3]);
    let what = format!("Actor.Trace: {SOURCE_FILTERS} (the live actor primitive PawnOnlyVol's PawnOnlyVolMesh)");
    x.refuses(pawn_src, args, not_ported(), &what);
    x.set(vol, "bCollideActors", Value::Bool(false));

    // 3. Volume.bBlockProjectiles == false: skipped for Projectile source.
    let (pvol, pvol_prim) = x.obstacle("Engine.Volume", "NoProjVol");
    x.set(pvol, "bBlockProjectiles", Value::Bool(false));
    toy.bounds.borrow_mut().insert(pvol_prim, MEETS);
    let proj = x.live("Engine.Projectile", "ToyProj");
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(proj), args).unwrap().0, Value::Object(None), "Projectile skips bBlockProjectiles=false volume");
    x.set(pvol, "bCollideActors", Value::Bool(false));

    // 4. Pawn.bIgnoreAllTraces == true: skipped.
    let (ign_pawn, ign_prim) = x.obstacle("Engine.Pawn", "IgnoredPawn");
    x.set(ign_pawn, "bIgnoreAllTraces", Value::Bool(true));
    toy.bounds.borrow_mut().insert(ign_prim, MEETS);
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(pawn_src), args).unwrap().0, Value::Object(None), "bIgnoreAllTraces Pawn skipped");
    x.set(ign_pawn, "bCollideActors", Value::Bool(false));

    // 5. ExtraTraceFlags bit 4 (EXTRA_NO_MOVERS) skips InterpActor.
    let (mover, mover_prim) = x.obstacle("Engine.InterpActor", "ToyMover");
    toy.bounds.borrow_mut().insert(mover_prim, MEETS);
    let mut args: Vec<Option<Value>> = x.link9([0.0; 3]).into_iter().map(Some).collect();
    args.extend([None, Some(Value::Int(EXTRA_NO_MOVERS as i32))]);
    assert_eq!(x.direct(pawn_src, args).unwrap(), Value::Object(None), "bit 4 clears MOVERS and skips InterpActor");
    x.set(mover, "bCollideActors", Value::Bool(false));

    // 6. Primitive BulletListener and BlockNonZeroExtent filters.
    let (fa, fp) = x.obstacle_of("Engine.Actor", "Engine.ToyFilterPrimitive", "Filtered");
    x.set(fp, "CollideActors", Value::Bool(true));
    x.set(fp, "BulletListener", Value::Bool(true));
    x.set(fp, "BlockNonZeroExtent", Value::Bool(true));
    toy.bounds.borrow_mut().insert(fp, MEETS);
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(pawn_src), args).unwrap().0, Value::Object(None), "BulletListener primitive skipped");
    x.set(fp, "BulletListener", Value::Bool(false));
    x.set(fp, "BlockNonZeroExtent", Value::Bool(false));
    let args = x.link9([0.0; 3]);
    assert_eq!(x.call(Some(pawn_src), args).unwrap().0, Value::Object(None), "BlockNonZeroExtent=false skipped");
    x.set(fa, "bCollideActors", Value::Bool(false));

    // 7. Terrain with TERRAIN bit (8192) cleared in flags skips cleanly.
    let (ground_clear, gp) = x.obstacle("Engine.Terrain", "GroundClear");
    toy.bounds.borrow_mut().insert(gp, MEETS);
    let q_no_terrain = Query {
        start: [0.0; 3],
        end: [0.0, 0.0, -200.0],
        extent: [1.0; 3],
        trace_actors: true,
        flags: trace_flags(true, 0) & !TERRAIN,
        has_hit_info: false,
    };
    assert!(matches!(answer(&x.vm, pawn_src, &q_no_terrain).unwrap(), TraceAnswer::Miss));
    x.set(ground_clear, "bDeleteMe", Value::Bool(true));

    // 8. Unloaded Owner-chain link refuses with NotPorted write-free.
    let actor_cls = x.vm.find_class("Engine.Actor").unwrap();
    let cold_owner = x.vm.space.alloc_stand_in(actor_cls, "ColdOwner", Origin::Resource { package: 0, index: -1 }).unwrap();
    let (chained, chained_prim) = x.obstacle("Engine.Actor", "ChainedObs");
    x.set(chained, "Owner", Value::Object(Some(cold_owner)));
    toy.bounds.borrow_mut().insert(chained_prim, MEETS);
    let args = x.link9([0.0; 3]);
    x.refuses(pawn_src, args, not_ported(), "Actor.Trace: the actor ColdOwner is not loaded (a load is a write)");
}

/// §3.3: BSP hit when `Actors` has no `WorldInfo` refuses with `NotPorted(LEVEL_HIT)` write-free.
#[test]
fn bsp_hit_without_world_info_refuses_not_ported() {
    let dir = std::env::temp_dir().join(format!("ow-world-trace-nowi-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (c, e, w, d) = (core(), engine(), willow(), definitions());
    let files: [(&str, &[u8]); 4] =
        [("Core.upk", &c), ("Engine.upk", &e), ("WillowGame.upk", &w), ("GD_ToyTrace.upk", &d)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    for class in ["Core.Object", "Engine.Actor", "Engine.Pawn", "WillowGame.WillowPawn", "WillowGame.WillowAIPawn"] {
        vm.find_class(class).unwrap();
    }
    let f = vm.find_function(PATH).unwrap();
    vm.register_native_for(f, Rc::new(trace)).unwrap();
    let actor = vm.find_class("Engine.Actor").unwrap();
    vm.add_service(Actors::new(actor)).unwrap();
    let t_cls = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let t = vm.space.alloc(t_cls, "NoWiTarget", None, Origin::Runtime).unwrap();
    let toy = Rc::new(Toy::default());
    toy.level.set(Some(Sweep::Hit { location: [0.0, 0.0, -100.0], normal: [0.0, 0.0, 1.0], fraction: 0.5 }));
    install_collision(&mut vm, toy).unwrap();
    let mut x = Fx { vm, dir };
    let args = x.link9([0.0; 3]);
    x.refuses(t, args, not_ported(), LEVEL_HIT);
}

#[test]
fn truncated_or_mismatched_hit_info_returns_script_error_write_free() {
    let (mut x, _toy) = fx(Some(Toy::default()));
    let t = x.target();
    let engine = x.live("Engine.Engine", "ToyEngine");
    let phys_mat = x.live("Core.Object", "ToyDefaultPhysMat");
    x.set(engine, "DefaultPhysMaterial", Value::Object(Some(phys_mat)));
    x.vm.add_service(EngineObject(engine)).unwrap();

    // 1. Truncated TraceHitInfo (too few field slots for Material..HitComponent) -> VmError::Script, write-free.
    let ty = x.vm.space.classes.struct_by_path("Core.Object.TraceHitInfo").unwrap();
    let short_hit = Value::structure(ty, vec![Value::Object(None)]);
    let mut args = x.link9([0.0; 3]);
    args.push(short_hit);
    let before = x.counters();
    match x.call(Some(t), args) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("truncated"), "{message}"),
        other => panic!("expected VmError::Script for truncated HitInfo, got {other:?}"),
    }
    assert_eq!(x.counters(), before, "truncated HitInfo error must be write-free");

    // 2. Mismatched struct type (Vector passed as HitInfo) -> VmError::Script, write-free.
    let mut args = x.link9([0.0; 3]);
    args.push(x.vector([0.0; 3]));
    let before = x.counters();
    match x.call(Some(t), args) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("TraceHitInfo"), "{message}"),
        other => panic!("expected VmError::Script for mismatched HitInfo type, got {other:?}"),
    }
    assert_eq!(x.counters(), before, "mismatched HitInfo error must be write-free");
}

/// Hub ruling L14-R5: without `NoLevelWorldGeometryTraceMiss`, a `NoLevel` world with a live colliding actor still
/// refuses `Actor.Trace(..., bTraceActors=false)` with `NO_BOUNDS`.
#[test]
fn l14_r5_disabled_no_level_still_refuses_no_bounds() {
    let (mut x, _) = fx(None);
    install_collision(&mut x.vm, Rc::new(crate::placement::NoLevel)).unwrap();
    let player = x.live("WillowGame.WillowPlayerPawn", "ToyPlayer");
    x.place(player);
    x.obstacle("Engine.Actor", "ToyProp");
    let args = vec![
        x.vector([9.0; 3]),
        x.vector([9.0; 3]),
        x.vector([0.0, 0.0, -200.0]),
        x.vector([0.0; 3]),
        Value::Bool(false),
        x.vector([12.0; 3]),
    ];
    x.refuses(player, args, layer(BOUNDS_LAYER), NO_BOUNDS);
    assert!(x.vm.log.is_empty());
}

/// Hub ruling L14-R5: with `NoLevelWorldGeometryTraceMiss` enabled on a `NoLevel` world, `bTraceActors=false` returns
/// a logged miss with zeroed `HitLocation` and `HitNormal`, while preflight refusals remain intact.
#[test]
fn l14_r5_enabled_no_level_world_geom_trace_returns_logged_miss() {
    let (mut x, _) = fx(None);
    install_collision(&mut x.vm, Rc::new(crate::placement::NoLevel)).unwrap();
    enable_no_level_world_geometry_trace_miss(&mut x.vm).unwrap();
    assert_eq!(x.vm.log, vec![NO_LEVEL_WORLD_GEOM_TRACE_MISS_SETUP.to_string()]);
    let player = x.live("WillowGame.WillowPlayerPawn", "ToyPlayer");
    x.place(player);
    x.obstacle("Engine.Actor", "ToyProp");
    // Preflight checks (e.g. negative extent) still run and refuse before the stand-in.
    let bad_args = vec![
        x.vector([9.0; 3]),
        x.vector([9.0; 3]),
        x.vector([0.0, 0.0, -200.0]),
        x.vector([0.0; 3]),
        Value::Bool(false),
        x.vector([-1.0, 0.0, 0.0]),
    ];
    x.refuses(player, bad_args, not_ported(), BAD_QUERY);
    assert_eq!(x.vm.log.len(), 1);
    // Valid world-geometry trace (`bTraceActors=false`) returns None, zeroes both outs, and logs the stand-in line.
    let args = vec![
        x.vector([9.0; 3]),
        x.vector([9.0; 3]),
        x.vector([0.0, 0.0, -200.0]),
        x.vector([0.0; 3]),
        Value::Bool(false),
        x.vector([12.0; 3]),
    ];
    let (ret, loc, norm) = x.call(Some(player), args).unwrap();
    assert_eq!(ret, Value::Object(None));
    assert_eq!(loc, x.vector([0.0; 3]));
    assert_eq!(norm, x.vector([0.0; 3]));
    assert_eq!(
        x.vm.log,
        vec![NO_LEVEL_WORLD_GEOM_TRACE_MISS_SETUP.to_string(), NO_LEVEL_WORLD_GEOM_TRACE_MISS_LINE.to_string()]
    );
}

/// Hub ruling L14-R5: even with `NoLevelWorldGeometryTraceMiss` enabled on `NoLevel`, `bTraceActors=true` still
/// refuses with `NO_BOUNDS`.
#[test]
fn l14_r5_enabled_no_level_with_trace_actors_true_still_refuses_no_bounds() {
    let (mut x, _) = fx(None);
    install_collision(&mut x.vm, Rc::new(crate::placement::NoLevel)).unwrap();
    enable_no_level_world_geometry_trace_miss(&mut x.vm).unwrap();
    let player = x.live("WillowGame.WillowPlayerPawn", "ToyPlayer");
    x.place(player);
    x.obstacle("Engine.Actor", "ToyProp");
    let args = vec![
        x.vector([9.0; 3]),
        x.vector([9.0; 3]),
        x.vector([0.0, 0.0, -200.0]),
        x.vector([0.0; 3]),
        Value::Bool(true),
        x.vector([12.0; 3]),
    ];
    x.refuses(player, args, layer(BOUNDS_LAYER), NO_BOUNDS);
    assert_eq!(x.vm.log, vec![NO_LEVEL_WORLD_GEOM_TRACE_MISS_SETUP.to_string()]);
}

/// Hub ruling L14-R5: on any collision service where `holds_no_geometry() == false` (such as `--map`),
/// `bTraceActors=false` still refuses with `NO_BOUNDS` even if `NoLevelWorldGeometryTraceMiss` is enabled.
#[test]
fn l14_r5_enabled_with_geometry_bearing_service_still_refuses_no_bounds() {
    let (mut x, _) = fx(Some(Toy::default()));
    enable_no_level_world_geometry_trace_miss(&mut x.vm).unwrap();
    let player = x.live("WillowGame.WillowPlayerPawn", "ToyPlayer");
    x.place(player);
    x.obstacle("Engine.Actor", "ToyProp");
    let args = vec![
        x.vector([9.0; 3]),
        x.vector([9.0; 3]),
        x.vector([0.0, 0.0, -200.0]),
        x.vector([0.0; 3]),
        Value::Bool(false),
        x.vector([12.0; 3]),
    ];
    x.refuses(player, args, layer(BOUNDS_LAYER), NO_BOUNDS);
    assert_eq!(x.vm.log, vec![NO_LEVEL_WORLD_GEOM_TRACE_MISS_SETUP.to_string()]);
}

/// Hub ruling L14-R5: `enable_no_level_world_geometry_trace_miss` refuses `ParityMode::Reference` and duplicate
/// registration in `ParityMode::Off`.
#[test]
fn l14_r5_enable_refuses_reference_and_duplicate() {
    let mut ref_vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    match enable_no_level_world_geometry_trace_miss(&mut ref_vm) {
        Err(VmError::Registration { key, .. }) => assert_eq!(key, NO_LEVEL_WORLD_GEOM_TRACE_MISS_KEY),
        other => panic!("expected Registration error in Reference, got {other:?}"),
    }
    assert!(ref_vm.log.is_empty());

    let mut off_vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    enable_no_level_world_geometry_trace_miss(&mut off_vm).unwrap();
    assert!(matches!(enable_no_level_world_geometry_trace_miss(&mut off_vm), Err(VmError::Registration { .. })));
}

/// Pre-Sol audit (#954): large finite BSP hit coordinates (`|location - start| > 1.84e19`) must not overflow `f32`
/// distance squared into a `NaN` shortened segment that silently skips competing actors; out-of-range BSP hit
/// fractions and overflowing swept boxes also refuse write-free with `NotPorted`.
#[test]
fn bsp_shortening_avoids_f32_dist_overflow_and_validates_fraction_and_swept_bounds() {
    let (mut x, toy) = fx(Some(Toy::default()));
    let toy = toy.unwrap();
    let t = x.target();

    // 1. Large finite trace where `dx * dx` would overflow f32 -> inf -> NaN scale if computed in f32:
    //    shortened segment must stay finite and still detect the competing actor instead of returning WorldInfo.
    let (_obs, obs_prim) = x.obstacle("Engine.Actor", "LargeSpanObs");
    toy.bounds.borrow_mut().insert(
        obs_prim,
        Bounds { min: [-1e19, -10.0, -10.0], max: [-1e18, 10.0, 10.0] },
    );
    toy.level.set(Some(Sweep::Hit {
        location: [0.0, 0.0, 0.0],
        normal: [-1.0, 0.0, 0.0],
        fraction: 0.5,
    }));
    let args = vec![
        x.vector([9.0; 3]),
        x.vector([9.0; 3]),
        x.vector([1e20, 0.0, 0.0]),
        x.vector([-1e20, 0.0, 0.0]),
        Value::Bool(true),
        x.vector([1.0; 3]),
    ];
    x.refuses(t, args, not_ported(), "Actor.Trace: the owner filters with a source actor (the live actor primitive LargeSpanObs's LargeSpanObsMesh)");

    // 2. Out-of-range BSP hit fraction (< 0.0 or > 1.0) refuses write-free with NotPorted(LEVEL_SWEEP).
    for bad_frac in [-0.1_f32, 1.5_f32] {
        toy.level.set(Some(Sweep::Hit {
            location: [0.0, 0.0, -10.0],
            normal: [0.0, 0.0, 1.0],
            fraction: bad_frac,
        }));
        let args = x.link9([0.0; 3]);
        x.refuses(t, args, not_ported(), LEVEL_SWEEP);
    }

    // 3. Swept-box f32 overflow (`start - extent = -inf`) refuses write-free with NotPorted(BAD_QUERY).
    toy.level.set(Some(Sweep::Clear));
    let overflow_args = vec![
        x.vector([9.0; 3]),
        x.vector([9.0; 3]),
        x.vector([0.0; 3]),
        x.vector([-3e38, 0.0, 0.0]),
        Value::Bool(true),
        x.vector([3e38, 0.0, 0.0]),
    ];
    x.refuses(t, overflow_args, not_ported(), BAD_QUERY);
}

/// Direct and inherited skipped properties (`DefStore::is_skipped_or_inherited`) refuse write-free with
/// `NotYet { NotRead }` across `resolve_trace_source` (`Controller.Pawn`) and `candidate_filtered_out`
/// (`Pawn.bIgnoreAllTraces`).
#[test]
fn skipped_direct_and_inherited_trace_properties_refuse_not_read() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let mut d = Declarations::new(&["Object", "Bool"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let actor = d.cls("Actor", object);
    d.prop("Object", actor, "Owner", actor);
    d.default_object(actor, "Actor");
    let ctrl = d.cls("Controller", actor);
    d.prop("Object", ctrl, "Pawn", actor);
    d.default_object(ctrl, "Controller");
    let pawn = d.cls("Pawn", actor);
    d.prop("Bool", pawn, "bIgnoreAllTraces", 0);
    d.default_object(pawn, "Pawn");
    let prim = d.cls("PrimitiveComponent", object);
    d.default_object(prim, "PrimitiveComponent");
    let engine = d.build();

    let mut p = PackageBuilder::new_empty();
    let pkg_engine = p.add_import("Core", "Package", 0, "Engine");
    let cls_ctrl = p.add_import("Core", "Class", pkg_engine, "Controller");
    let cls_pawn = p.add_import("Core", "Class", pkg_engine, "Pawn");
    let none = p.none();

    let mut c_arch_body = 0i32.to_le_bytes().to_vec();
    c_arch_body.extend(p.tag("Pawn", "IntProperty", &[0u8; 8]));
    c_arch_body.extend_from_slice(&none);
    let c_arch = p.add_export(cls_ctrl, "Ctrl_DirectSkip", c_arch_body);
    let mut c_child_body = 0i32.to_le_bytes().to_vec();
    c_child_body.extend_from_slice(&none);
    let mut c_child = Export::new(cls_ctrl, "Ctrl_InheritedSkip", c_child_body);
    c_child.archetype = c_arch;
    p.add_export_with(c_child);

    let mut p_arch_body = 0i32.to_le_bytes().to_vec();
    p_arch_body.extend(p.tag("bIgnoreAllTraces", "IntProperty", &[0u8; 8]));
    p_arch_body.extend_from_slice(&none);
    let p_arch = p.add_export(cls_pawn, "Pawn_DirectSkip", p_arch_body);
    let mut p_child_body = 0i32.to_le_bytes().to_vec();
    p_child_body.extend_from_slice(&none);
    let mut p_child = Export::new(cls_pawn, "Pawn_InheritedSkip", p_child_body);
    p_child.archetype = p_arch;
    p.add_export_with(p_child);
    let gd = p.build();

    let dir = std::env::temp_dir().join(format!("ow-world-actor-trace-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", engine.as_slice()), ("GD_SkipTrace.upk", gd.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let load = |defs: &mut DefStore, space: &mut ObjectSpace, path: &str| {
        let h = defs.find(space, &ow_core::ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        defs.load(space, h).unwrap()
    };
    let ctrl_direct = load(&mut defs, &mut space, "GD_SkipTrace.Ctrl_DirectSkip");
    let ctrl_inherited = load(&mut defs, &mut space, "GD_SkipTrace.Ctrl_InheritedSkip");
    let pawn_direct = load(&mut defs, &mut space, "GD_SkipTrace.Pawn_DirectSkip");
    let pawn_inherited = load(&mut defs, &mut space, "GD_SkipTrace.Pawn_InheritedSkip");
    let prim_cls = defs.class_id(&mut space, "Engine.PrimitiveComponent").unwrap();
    let prim_obj = space.alloc(prim_cls, "Part", None, Origin::Runtime).unwrap();
    let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let q = Query {
        start: [0.0; 3],
        end: [10.0, 0.0, 0.0],
        extent: [0.0; 3],
        trace_actors: true,
        flags: trace_flags(true, 0),
        has_hit_info: false,
    };

    for (label, ctrl_obj) in [("direct", ctrl_direct), ("inherited", ctrl_inherited)] {
        let err = resolve_trace_source(&vm, ctrl_obj).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "resolve_trace_source {label} skipped Pawn: {err:?}"
        );
    }
    for (label, pawn_obj) in [("direct", pawn_direct), ("inherited", pawn_inherited)] {
        let err = candidate_filtered_out(&vm, prim_obj, pawn_obj, ctrl_direct, &q).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "candidate_filtered_out {label} skipped bIgnoreAllTraces: {err:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}
