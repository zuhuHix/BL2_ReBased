//! The spawn's extent (lane IMPL-LINK9-EXTENT, NATIVE_SPAWN_EXTENT.md) on invented classes with the game's class and
//! field names (AGENTS.md rule 9). AI-assisted (Claude Code).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::{Bounds, BOUNDING_CYLINDER_OF, EXTENT_RECORD, Mode, SpawnCollision, Sweep, Test, actor_walk, box_cylinder, extent, trace_filter};
use crate::world::bounding_cylinder::{BOUNDS_LAYER, REFUSAL_L};

struct Fx {
    vm: Vm,
}

fn vm_of(s: ObjectSpace) -> Vm {
    Vm::new(s, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off)
}

fn fx() -> Fx {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
    let decls = vec![
        d(&mut s, "bAttached", PropKind::Bool),
        d(&mut s, "CollideActors", PropKind::Bool),
        d(&mut s, "BulletListener", PropKind::Bool),
    ];
    let primitive = s.classes.define("Engine.PrimitiveComponent", Some(object), decls).unwrap();
    // A primitive class whose per-component check was not read (lane IMPL-SKIP-FLAG).
    s.classes.define("Engine.SkeletalMeshComponent", Some(primitive), vec![]).unwrap();
    // Review r1 of #660, item 2: a primitive whose BulletListener is declared as an int.
    let decls = vec![d(&mut s, "BulletListener", PropKind::Int)];
    s.classes.define("Test.IntSkipComponent", Some(primitive), decls).unwrap();
    let decls = vec![d(&mut s, "CollisionRadius", PropKind::Float), d(&mut s, "CollisionHeight", PropKind::Float)];
    s.classes.define("Engine.CylinderComponent", Some(primitive), decls).unwrap();
    s.classes.define("Test.AudioComponent", Some(object), vec![]).unwrap();
    let decls = vec![
        d(&mut s, "CollisionComponent", obj.clone()),
        d(&mut s, "Components", PropKind::Array(Box::new(obj.clone()))),
    ];
    let actor = s.classes.define("Engine.Actor", Some(object), decls).unwrap();
    let decls = vec![d(&mut s, "CylinderComponent", obj)];
    let pawn = s.classes.define("Engine.Pawn", Some(actor), decls).unwrap();
    let willow_pawn = s.classes.define("WillowGame.WillowPawn", Some(pawn), vec![]).unwrap();
    s.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), vec![]).unwrap();
    s.classes.define("WillowGame.WillowPlayerPawn", Some(willow_pawn), vec![]).unwrap();
    s.classes.define("Test.OtherActor", Some(actor), vec![]).unwrap();
    Fx { vm: vm_of(s) }
}

impl Fx {
    fn class(&self, p: &str) -> ClassId {
        self.vm.space.classes.by_path(p).unwrap()
    }

    fn obj(&mut self, class: &str) -> ObjRef {
        let c = self.class(class);
        self.vm.space.alloc(c, "Test", None, Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn cylinder(&mut self, r: f32, h: f32) -> ObjRef {
        let c = self.obj("Engine.CylinderComponent");
        self.set(c, "CollisionRadius", Value::Float(r));
        self.set(c, "CollisionHeight", Value::Float(h));
        c
    }

    fn primitive(&mut self, attached: bool, collides: bool) -> ObjRef {
        let c = self.obj("Engine.PrimitiveComponent");
        self.set(c, "bAttached", Value::Bool(attached));
        self.set(c, "CollideActors", Value::Bool(collides));
        c
    }

    fn components(&mut self, o: ObjRef, list: Vec<Option<ObjRef>>) {
        self.set(o, "Components", Value::array(list.into_iter().map(Value::Object).collect()));
    }
}

fn not_read(e: VmError) -> String {
    match e {
        VmError::NotYet(n) => {
            assert_eq!((n.missing, n.record), (Missing::NotRead, EXTENT_RECORD));
            n.what.into_owned()
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
}

fn not_ported(e: VmError) -> String {
    match e {
        VmError::NotYet(n) => {
            assert_eq!((n.missing, n.record), (Missing::NotPorted, super::RECORD_GAPS));
            n.what.into_owned()
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
}

/// A cylinder `CollisionComponent` gives its radius and height, on any class.
#[test]
fn a_cylinder_collision_component_gives_its_extent() {
    let mut x = fx();
    let t = x.obj("Test.OtherActor");
    let c = x.cylinder(30.0, 60.0);
    x.set(t, "CollisionComponent", Value::Object(Some(c)));
    assert_eq!(extent(&x.vm, t).unwrap(), [30.0, 30.0, 60.0]);
}

/// The pawns' rule (section 3): a separate cylinder `CylinderComponent`, on each of the four classes.
#[test]
fn a_pawn_s_separate_cylinder_component_gives_its_extent() {
    for class in ["Engine.Pawn", "WillowGame.WillowPawn", "WillowGame.WillowAIPawn", "WillowGame.WillowPlayerPawn"] {
        let mut x = fx();
        let t = x.obj(class);
        let c = x.cylinder(20.0, 44.0);
        x.set(t, "CylinderComponent", Value::Object(Some(c)));
        assert_eq!(extent(&x.vm, t).unwrap(), [20.0, 20.0, 44.0], "{class}");
    }
}

/// Link 9's template (section 4): a player pawn with no collision cylinder and only unattached components (and one
/// that is not a primitive) has the zero extent; a `CylinderComponent` that is not a cylinder falls to the same rule.
#[test]
fn a_pawn_without_a_cylinder_and_unattached_components_has_the_zero_extent() {
    let mut x = fx();
    let t = x.obj("WillowGame.WillowPlayerPawn");
    let (a, b, audio) = (x.primitive(false, true), x.primitive(false, false), x.obj("Test.AudioComponent"));
    x.components(t, vec![Some(a), None, Some(b), Some(audio)]);
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3]);
    let not_a_cylinder = x.primitive(false, true);
    x.set(t, "CylinderComponent", Value::Object(Some(not_a_cylinder)));
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3]);
    // An attached primitive that does not collide does not qualify either.
    let quiet = x.primitive(true, false);
    x.components(t, vec![Some(quiet)]);
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3]);
}

/// `Actor`'s rule on an attached colliding primitive reads the skip flag (lane IMPL-SKIP-FLAG,
/// NATIVE_COMPONENT_SKIP_FLAG.md section 5, test 6): set, the entry is skipped and the extent stays (0, 0, 0); clear,
/// the component check passes a `PrimitiveComponent` and the bounds step is refusal L's `LayerAbsent`; a class whose
/// check was not read is the check's `NotRead`. Nothing changes on any path.
#[test]
fn an_attached_colliding_primitive_reads_the_skip_flag() {
    let mut x = fx();
    let t = x.obj("Engine.Actor");
    let p = x.primitive(true, true);
    x.components(t, vec![Some(p)]);
    let marks = |x: &Fx| (x.vm.space.heap.committed_writes(), x.vm.rng.draws(), (x.vm.defs.load_transitions() + x.vm.class_code_loads()), x.vm.space.names.len());
    let before = marks(&x);
    match extent(&x.vm, t).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::LayerAbsent(BOUNDS_LAYER), "{n}");
            assert_eq!((n.what.as_ref(), n.record), (REFUSAL_L, EXTENT_RECORD));
        }
        other => panic!("expected L, got {other:?}"),
    }
    assert_eq!(marks(&x), before);
    let skel = x.obj("Engine.SkeletalMeshComponent");
    x.set(skel, "bAttached", Value::Bool(true));
    x.set(skel, "CollideActors", Value::Bool(true));
    x.components(t, vec![Some(skel)]);
    let before = marks(&x);
    match extent(&x.vm, t).unwrap_err() {
        // IMPL-COMPONENT-CHECK (section 6.1 test 5): the skeletal entry passes the check and meets step 8's L.
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::LayerAbsent(BOUNDS_LAYER), "{n}");
            assert_eq!((n.what.as_ref(), n.record), (REFUSAL_L, EXTENT_RECORD));
        }
        other => panic!("expected L, got {other:?}"),
    }
    assert_eq!(marks(&x), before);
    for c in [p, skel] {
        x.set(c, "BulletListener", Value::Bool(true));
    }
    x.components(t, vec![Some(p), Some(skel)]);
    let before = marks(&x);
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3], "bullet listeners are skipped");
    assert_eq!(marks(&x), before);
    // Review r1 of #660, item 3b: the clear `CylinderComponent` the note names, in `Components` with
    // `CollisionComponent` unset (so the cylinder shortcut is not taken): the bounds step's L.
    let cyl = x.cylinder(64.0, 20.0);
    x.set(cyl, "bAttached", Value::Bool(true));
    x.set(cyl, "CollideActors", Value::Bool(true));
    x.set(t, "CollisionComponent", Value::Object(None));
    x.components(t, vec![Some(cyl)]);
    let before = marks(&x);
    match extent(&x.vm, t).unwrap_err() {
        VmError::NotYet(n) => assert_eq!((n.missing, n.what.as_ref()), (Missing::LayerAbsent(BOUNDS_LAYER), REFUSAL_L)),
        other => panic!("expected L, got {other:?}"),
    }
    assert_eq!(marks(&x), before);
    // Review r1 of #660, item 2: an int declaration holding a bool is a data error naming the field.
    let odd = x.obj("Test.IntSkipComponent");
    x.set(odd, "bAttached", Value::Bool(true));
    x.set(odd, "CollideActors", Value::Bool(true));
    let class = x.vm.space.heap.get(odd).unwrap().class;
    let p = x.vm.space.prop(class, "BulletListener").unwrap();
    *x.vm.space.slot_mut(odd, PropAddr::scalar(p)).unwrap() = Value::Bool(true);
    x.components(t, vec![Some(odd)]);
    let before = marks(&x);
    match extent(&x.vm, t).unwrap_err() {
        VmError::Script { function, message } => assert!(function.contains("BulletListener") || message.contains("BulletListener"), "{message}"),
        other => panic!("expected a data error, got {other:?}"),
    }
    assert_eq!(marks(&x), before);
}

/// Any `Engine.Actor` subclass takes `Actor`'s default rule (NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md section 1);
/// classes outside `Engine.Actor` or through an engine-native stand-in refuse with `NotPorted`.
#[test]
fn actor_subclasses_take_actor_default_and_non_actor_is_not_ported() {
    let mut x = fx();
    let t = x.obj("Test.OtherActor");
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3]);
    // A class that does not inherit from Engine.Actor refuses with NotPorted.
    let object = x.vm.space.classes.by_path("Core.Object").unwrap();
    let obj = PropKind::Object { class: object };
    let non_actor = x
        .vm
        .space
        .classes
        .define(
            "Test.NonActorTemplate",
            Some(object),
            vec![PropertyDecl::new(x.vm.space.names.intern("CollisionComponent"), obj)],
        )
        .unwrap();
    let bad = x.vm.space.alloc(non_actor, "NonActor", None, Origin::Runtime).unwrap();
    assert_eq!(not_ported(extent(&x.vm, bad).unwrap_err()), format!("{BOUNDING_CYLINDER_OF} Test.NonActorTemplate"));
    // An engine-native stand-in template class refuses with NotPorted.
    let native_cls = x
        .vm
        .space
        .classes
        .define(
            "Test.NativeTemplate",
            Some(object),
            vec![PropertyDecl::new(x.vm.space.names.intern("CollisionComponent"), PropKind::Object { class: object })],
        )
        .unwrap();
    x.vm.space.classes.mark_native(native_cls).unwrap();
    let native_obj = x.vm.space.alloc(native_cls, "NativeTpl", None, Origin::Runtime).unwrap();
    assert_eq!(not_ported(extent(&x.vm, native_obj).unwrap_err()), format!("{BOUNDING_CYLINDER_OF} Test.NativeTemplate"));
}

/// Full `GetBoundingCylinder` hierarchy (NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md section 1):
/// `NavigationPoint` subclasses read `CylinderComponent` (even when it equals `CollisionComponent` or is any object
/// with radius/height); `Pawn` subclasses read `CylinderComponent` when distinct from `CollisionComponent`;
/// unloaded/slotless cylinder components refuse with `NotPorted`, and non-scalar field declarations are Script errors.
#[test]
fn hierarchy_dispatch_covers_navigation_point_pawn_subclasses_residency_and_field_kinds() {
    let mut x = fx();
    let actor = x.class("Engine.Actor");
    let pawn = x.class("Engine.Pawn");
    let object = x.class("Core.Object");
    let obj = PropKind::Object { class: object };
    let nav = x
        .vm
        .space
        .classes
        .define("Engine.NavigationPoint", Some(actor), vec![PropertyDecl::new(x.vm.space.names.intern("CylinderComponent"), obj.clone())])
        .unwrap();
    let nav_sub = x.vm.space.classes.define("Test.SubNavPoint", Some(nav), vec![]).unwrap();
    let pawn_sub = x.vm.space.classes.define("Test.SubPawn", Some(pawn), vec![]).unwrap();
    // NavigationPoint subclass with CylinderComponent returns its radius/height; without, falls back to Actor default.
    let np = x.vm.space.alloc(nav_sub, "NP", None, Origin::Runtime).unwrap();
    assert_eq!(extent(&x.vm, np).unwrap(), [0.0; 3]);
    let cyl = x.cylinder(25.0, 50.0);
    x.set(np, "CylinderComponent", Value::Object(Some(cyl)));
    assert_eq!(extent(&x.vm, np).unwrap(), [25.0, 25.0, 50.0]);
    // Pawn subclass with distinct CylinderComponent returns its radius/height.
    let ps = x.vm.space.alloc(pawn_sub, "PS", None, Origin::Runtime).unwrap();
    x.set(ps, "CylinderComponent", Value::Object(Some(cyl)));
    assert_eq!(extent(&x.vm, ps).unwrap(), [25.0, 25.0, 50.0]);
    // Slotless/unloaded cylinder component refuses with NotPorted.
    let cyl_class = x.class("Engine.CylinderComponent");
    let stand_in_cyl = x.vm.space.alloc_stand_in(cyl_class, "LazyCyl", Origin::Resource { package: 0, index: -1 }).unwrap();
    x.set(ps, "CylinderComponent", Value::Object(Some(stand_in_cyl)));
    let what = not_ported(extent(&x.vm, ps).unwrap_err());
    assert!(what.contains("a cylinder component the store has not loaded"), "{what}");
    // Static-array float property on CollisionRadius is rejected as a Script error.
    let mut bad_rad = PropertyDecl::new(x.vm.space.names.intern("CollisionRadius"), PropKind::Float);
    bad_rad.array_dim = 2;
    let bad_cyl_cls = x
        .vm
        .space
        .classes
        .define(
            "Test.ArrayRadiusCylinder",
            Some(x.class("Engine.PrimitiveComponent")),
            vec![bad_rad, PropertyDecl::new(x.vm.space.names.intern("CollisionHeight"), PropKind::Float)],
        )
        .unwrap();
    let bad_cyl = x.vm.space.alloc(bad_cyl_cls, "BadCyl", None, Origin::Runtime).unwrap();
    x.set(np, "CylinderComponent", Value::Object(Some(bad_cyl)));
    assert!(matches!(extent(&x.vm, np), Err(VmError::Script { .. })));
}

/// The box's cylinder (section 2, step 3): radius the horizontal half-diagonal, half height half the height.
#[test]
fn the_box_cylinder_is_the_half_diagonal_and_half_height() {
    assert_eq!(box_cylinder(&[]), [0.0; 3]);
    assert_eq!(box_cylinder(&[([0.0; 3], [3.0, 4.0, 5.0])]), [5.0, 5.0, 5.0]);
    // Two boxes: x from -1 to 5, y from -4 to 4, z from 0 to 2: half sizes 3, 4 and 1.
    let union = box_cylinder(&[([0.0, 0.0, 1.0], [1.0, 4.0, 1.0]), ([4.0, 0.0, 1.0], [1.0, 1.0, 0.5])]);
    assert_eq!(union, [5.0, 5.0, 1.0]);
}

/// A loaded stand-in with no slots among the `Components` is a named `NotPorted`, not a read of missing slots.
#[test]
fn a_stand_in_primitive_entry_is_not_ported() {
    let mut x = fx();
    let t = x.obj("Engine.Actor");
    let c = x.class("Engine.PrimitiveComponent");
    let stand_in = x.vm.space.alloc_stand_in(c, "StandIn", Origin::Resource { package: 0, index: -1 }).unwrap();
    x.components(t, vec![Some(stand_in)]);
    let what = not_ported(extent(&x.vm, t).unwrap_err());
    assert!(what.contains("a stand-in with no slots"), "{what}");
}

/// A field the classes do not declare is bad data, a `VmError::Script` naming it (NATIVE_SPAWN_EXTENT.md section 5).
#[test]
fn a_field_the_classes_do_not_declare_is_a_script_error() {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let primitive = s.classes.define("Engine.PrimitiveComponent", Some(object), vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let decls = vec![
        PropertyDecl::new(s.names.intern("CollisionComponent"), obj.clone()),
        PropertyDecl::new(s.names.intern("Components"), PropKind::Array(Box::new(obj))),
    ];
    let actor = s.classes.define("Engine.Actor", Some(object), decls).unwrap();
    let mut vm = vm_of(s);
    let t = vm.space.alloc(actor, "Test", None, Origin::Runtime).unwrap();
    let c = vm.space.alloc(primitive, "Test", None, Origin::Runtime).unwrap();
    let p = vm.space.prop(actor, "Components").unwrap();
    vm.space.write(t, PropAddr::scalar(p), Value::array(vec![Value::Object(Some(c))])).unwrap();
    match extent(&vm, t).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("declares no bAttached"), "{message}"),
        other => panic!("expected a Script error, got {other:?}"),
    }
}

/// Lane UNDECLARED-COMPONENT-CLASS: a `Components` entry whose class is an engine-native stand-in (no package export)
/// is `NotRead` naming that class, before any skip decision and write-free; a package class that is not a primitive
/// is still skipped, and a primitive takes its usual path.
#[test]
fn a_native_stand_in_component_class_is_not_read_and_a_package_one_is_decided() {
    let mut x = fx();
    let t = x.obj("Engine.Actor");
    // As the definition store makes one for a class with no package export: defined under Core.Object, native.
    let object = x.vm.space.classes.by_path("Core.Object").unwrap();
    let native = x.vm.space.classes.define("Test.NativeOnlyComponent", Some(object), vec![]).unwrap();
    x.vm.space.classes.mark_native(native).unwrap();
    let entry = x.vm.space.alloc_stand_in(native, "Native", Origin::Resource { package: 0, index: -1 }).unwrap();
    let audio = x.obj("Test.AudioComponent");
    x.components(t, vec![Some(audio), Some(entry)]);
    let vm = &x.vm;
    let before = (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.space.names.len());
    let what = not_read(extent(&x.vm, t).unwrap_err());
    assert!(what.contains("engine-native stand-in class") && what.contains("Test.NativeOnlyComponent"), "{what}");
    assert!(what.starts_with(BOUNDING_CYLINDER_OF), "{what}");
    let vm = &x.vm;
    let after = (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.space.names.len());
    assert_eq!(after, before, "write-free, load-free, draw-free and intern-free");
    // A defined non-primitive alone is skipped: the zero extent.
    x.components(t, vec![Some(audio)]);
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3]);
    // A defined primitive, unattached, is decided as before (not counted).
    let quiet = x.primitive(false, true);
    x.components(t, vec![Some(audio), Some(quiet)]);
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3]);
}

/// Review r1 of #681: with no `Engine.PrimitiveComponent` in the class table, a native stand-in entry is still
/// `NotRead`, not a silent zero extent; a package entry is skipped (nothing can be a primitive then).
#[test]
fn a_native_stand_in_is_not_read_even_with_no_primitive_class_in_the_table() {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let decls = vec![
        PropertyDecl::new(s.names.intern("CollisionComponent"), obj.clone()),
        PropertyDecl::new(s.names.intern("Components"), PropKind::Array(Box::new(obj))),
    ];
    s.classes.define("Engine.Actor", Some(object), decls).unwrap();
    s.classes.define("Test.AudioComponent", Some(object), vec![]).unwrap();
    let native = s.classes.define("Test.NativeOnlyComponent", Some(object), vec![]).unwrap();
    s.classes.mark_native(native).unwrap();
    let mut x = Fx { vm: vm_of(s) };
    assert!(x.vm.space.classes.by_path("Engine.PrimitiveComponent").is_none());
    let t = x.obj("Engine.Actor");
    let audio = x.obj("Test.AudioComponent");
    let entry = x.vm.space.alloc_stand_in(native, "Native", Origin::Resource { package: 0, index: -1 }).unwrap();
    x.components(t, vec![Some(audio)]);
    assert_eq!(extent(&x.vm, t).unwrap(), [0.0; 3], "a package entry is skipped");
    x.components(t, vec![Some(audio), Some(entry)]);
    let what = not_read(extent(&x.vm, t).unwrap_err());
    assert!(what.contains("engine-native stand-in class") && what.contains("Test.NativeOnlyComponent"), "{what}");
}

/// A collision service that holds one bounds for every part (or none) and a clear level (lane LIVE-COLLISION-STANDIN).
struct OneBounds(Option<Bounds>);

impl SpawnCollision for OneBounds {
    fn box_test(&self, _extent: [f32; 3], _at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
        Ok(Test::Clear)
    }
    fn box_sweep(&self, _extent: [f32; 3], _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }
    fn point_sweep(&self, _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }
    fn actor_bounds(&self, _space: &ObjectSpace, _part: ObjRef) -> Result<Option<Bounds>, VmError> {
        Ok(self.0)
    }
}

/// A world with no `Engine.PrimitiveComponent` in its class table: an `Actor` (in the actor list) whose
/// `CollisionComponent` is a native stand-in part. Returns (fixture, actor).
fn standin_world(primitive: bool) -> (Fx, ObjRef) {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    if primitive {
        s.classes.define("Engine.PrimitiveComponent", Some(object), vec![]).unwrap();
    }
    let decls = vec![
        PropertyDecl::new(s.names.intern("CollisionComponent"), obj.clone()),
        PropertyDecl::new(s.names.intern("Components"), PropKind::Array(Box::new(obj))),
    ];
    let actor_class = s.classes.define("Engine.Actor", Some(object), decls).unwrap();
    let native = s.classes.define("Test.NativeOnlyComponent", Some(object), vec![]).unwrap();
    s.classes.mark_native(native).unwrap();
    let mut x = Fx { vm: vm_of(s) };
    x.vm.add_service(crate::actors::Actors::new(actor_class)).unwrap();
    let actor = x.obj("Engine.Actor");
    let part = x.vm.space.alloc_stand_in(native, "NativePart", Origin::Resource { package: 0, index: -1 }).unwrap();
    x.set(actor, "CollisionComponent", Value::Object(Some(part)));
    // The list needs a WorldInfo first; a plain actor with no parts stands in for it.
    let world_info = x.obj("Engine.Actor");
    let list = crate::actors::actors_of(&x.vm).unwrap();
    list.borrow_mut().place_world_info(world_info).unwrap();
    list.borrow_mut().place(actor).unwrap();
    (x, actor)
}

const REGION: Bounds = Bounds { min: [-1.0; 3], max: [1.0; 3] };

/// Review r1 of #683: the source actor's own stand-in part is left out of the touch's walk whatever its class; the same
/// part on another actor refuses with the query's `NotRead`.
#[test]
fn the_source_actor_s_own_stand_in_part_is_left_out() {
    let (mut x, actor) = standin_world(true);
    let elsewhere = x.obj("Engine.Actor");
    let model = OneBounds(Some(REGION));
    let unloaded = |_: ObjRef| false;
    let own = trace_filter::Source { actor, unloaded: &unloaded, admission_established: false };
    let walk = |source| actor_walk(&x.vm, &model, trace_filter::Query::PointLine, REGION, source, "touch", "R");
    assert!(walk(Some(&own)).unwrap().is_empty(), "the source's own part");
    let other = trace_filter::Source { actor: elsewhere, unloaded: &unloaded, admission_established: false };
    let VmError::NotYet(n) = walk(Some(&other)).unwrap_err() else { panic!() };
    assert_eq!((n.missing, n.record), (Missing::NotPorted, "R"));
    assert!(n.what.contains(trace_filter::STAND_IN_PART), "{}", n.what);
}

/// Review r1 of #683: with no `PrimitiveComponent` in the table the spawn's walk still runs: a stand-in part whose
/// bounds meet the query refuses, disjoint bounds leave it out, and with no actor list the walk is `LayerAbsent`.
#[test]
fn with_no_primitive_class_the_spawn_walk_still_refuses_a_stand_in_part() {
    let (x, _) = standin_world(false);
    assert!(x.vm.space.classes.by_path("Engine.PrimitiveComponent").is_none());
    let kind = trace_filter::Query::BoxTest { zero_extent: false, complex: false };
    let meeting = OneBounds(Some(REGION));
    let VmError::NotYet(n) = actor_walk(&x.vm, &meeting, kind, REGION, None, "spot", "R").unwrap_err() else { panic!() };
    assert_eq!(n.missing, Missing::NotPorted);
    let far = OneBounds(Some(Bounds { min: [50.0; 3], max: [60.0; 3] }));
    assert!(actor_walk(&x.vm, &far, kind, REGION, None, "spot", "R").unwrap().is_empty());
    let bare = Fx { vm: vm_of(ObjectSpace::new()) };
    let VmError::NotYet(n) = actor_walk(&bare.vm, &far, kind, REGION, None, "spot", "R").unwrap_err() else { panic!() };
    assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n:?}");
}

/// Lane WALK-INVALID-BOUNDS: a stand-in part with bounds that are not finite and ordered is not ruled out by them (as
/// in `Actor.Trace`): the walk gives the stand-in refusal.
#[test]
fn invalid_bounds_do_not_rule_out_a_stand_in_part() {
    let (x, _) = standin_world(true);
    for b in [Bounds { min: [f32::NAN; 3], max: [60.0; 3] }, Bounds { min: [60.0; 3], max: [50.0; 3] }] {
        let model = OneBounds(Some(b));
        let kind = trace_filter::Query::BoxTest { zero_extent: false, complex: false };
        let VmError::NotYet(n) = actor_walk(&x.vm, &model, kind, REGION, None, "spot", "R").unwrap_err() else { panic!() };
        assert_eq!((n.missing, n.record), (Missing::NotPorted, "R"));
        assert!(n.what.contains(trace_filter::STAND_IN_PART), "{}", n.what);
    }
}

/// NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md section 4: `FindTouchingActors` refuses with `NotPorted` when
/// `actor.Touching` is non-empty, skips actors whose `Base` chain reaches `actor`, and rejects malformed `Touching`
/// declarations as `VmError::Script`.
#[test]
fn find_touching_actors_checks_touching_list_and_base_chain() {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
    let prim_decls = vec![d(&mut s, "CollideActors", PropKind::Bool)];
    let primitive = s.classes.define("Engine.PrimitiveComponent", Some(object), prim_decls).unwrap();
    let actor_decls = vec![
        d(&mut s, "bDeleteMe", PropKind::Bool),
        d(&mut s, "bCollideActors", PropKind::Bool),
        d(&mut s, "Base", obj.clone()),
        d(&mut s, "CollisionComponent", obj.clone()),
        d(&mut s, "Components", PropKind::Array(Box::new(obj.clone()))),
        d(&mut s, "Touching", PropKind::Array(Box::new(obj))),
    ];
    let actor_cls = s.classes.define("Engine.Actor", Some(object), actor_decls).unwrap();
    let bad_touch_decl = d(&mut s, "Touching", PropKind::Int);
    let bad_touch_cls = s
        .classes
        .define("Test.BadTouchingActor", Some(actor_cls), vec![bad_touch_decl])
        .unwrap();
    let mut x = Fx { vm: vm_of(s) };
    x.vm.add_service(crate::actors::Actors::new(actor_cls)).unwrap();
    let wi = x.obj("Engine.Actor");
    let a = x.obj("Engine.Actor");
    let other = x.obj("Engine.Actor");
    let p = x.vm.space.alloc(primitive, "P", None, Origin::Runtime).unwrap();
    x.set(p, "CollideActors", Value::Bool(true));
    x.set(other, "bCollideActors", Value::Bool(true));
    x.set(other, "CollisionComponent", Value::Object(Some(p)));
    // Based on `a`: skipped even with a colliding primitive and no collision service!
    x.set(other, "Base", Value::Object(Some(a)));
    let list = crate::actors::actors_of(&x.vm).unwrap();
    list.borrow_mut().place_world_info(wi).unwrap();
    list.borrow_mut().place(a).unwrap();
    list.borrow_mut().place(other).unwrap();
    let zero_loc = Value::None;
    super::after_pre_begin_play(&x.vm, a, true, &zero_loc, &zero_loc).unwrap();
    // Non-empty Touching list refuses with NotPorted.
    x.set(a, "Touching", Value::array(vec![Value::Object(Some(other))]));
    let what = not_ported(super::after_pre_begin_play(&x.vm, a, true, &zero_loc, &zero_loc).unwrap_err());
    assert!(what.contains("non-empty Touching list"), "{what}");
    // Wrong-kind Touching declaration returns VmError::Script.
    let bad = x.vm.space.alloc(bad_touch_cls, "Bad", None, Origin::Runtime).unwrap();
    assert!(matches!(super::after_pre_begin_play(&x.vm, bad, true, &zero_loc, &zero_loc), Err(VmError::Script { .. })));
}

#[test]
fn find_touching_actors_rejects_unsound_actor_region_and_static_arrays() {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
    let vec_fields = vec![
        d(&mut s, "X", PropKind::Float),
        d(&mut s, "Y", PropKind::Float),
        d(&mut s, "Z", PropKind::Float),
    ];
    let vec_id = s.classes.define_struct("Core.Object.Vector", None, vec_fields).unwrap();
    let prim_decls = vec![d(&mut s, "CollideActors", PropKind::Bool)];
    let primitive = s.classes.define("Engine.PrimitiveComponent", Some(object), prim_decls).unwrap();
    let cyl_decls = vec![
        d(&mut s, "CollisionRadius", PropKind::Float),
        d(&mut s, "CollisionHeight", PropKind::Float),
    ];
    let cylinder = s.classes.define("Engine.CylinderComponent", Some(primitive), cyl_decls).unwrap();
    let actor_decls = vec![
        d(&mut s, "bDeleteMe", PropKind::Bool),
        d(&mut s, "bCollideActors", PropKind::Bool),
        d(&mut s, "Base", obj.clone()),
        d(&mut s, "CollisionComponent", obj.clone()),
        d(&mut s, "Components", PropKind::Array(Box::new(obj.clone()))),
        d(&mut s, "Touching", PropKind::Array(Box::new(obj))),
    ];
    let actor_cls = s.classes.define("Engine.Actor", Some(object), actor_decls).unwrap();
    let mut static_collide = d(&mut s, "bCollideActors", PropKind::Bool);
    static_collide.array_dim = 2;
    let bad_other_cls = s.classes.define("Test.StaticCollideActor", Some(actor_cls), vec![static_collide]).unwrap();

    let mut x = Fx { vm: vm_of(s) };
    x.vm.add_service(crate::actors::Actors::new(actor_cls)).unwrap();
    super::install_collision(&mut x.vm, std::rc::Rc::new(OneBounds(Some(Bounds { min: [500.0; 3], max: [510.0; 3] })))).unwrap();
    let wi = x.obj("Engine.Actor");
    let a = x.obj("Engine.Actor");
    let cyl = x.vm.space.alloc(cylinder, "Cyl", None, Origin::Runtime).unwrap();
    x.set(cyl, "CollisionRadius", Value::Float(10.0));
    x.set(cyl, "CollisionHeight", Value::Float(20.0));
    x.set(a, "CollisionComponent", Value::Object(Some(cyl)));
    let other = x.obj("Engine.Actor");
    let p = x.vm.space.alloc(primitive, "P", None, Origin::Runtime).unwrap();
    x.set(p, "CollideActors", Value::Bool(true));
    x.set(other, "bCollideActors", Value::Bool(true));
    x.set(other, "CollisionComponent", Value::Object(Some(p)));
    let list = crate::actors::actors_of(&x.vm).unwrap();
    list.borrow_mut().place_world_info(wi).unwrap();
    list.borrow_mut().place(a).unwrap();
    list.borrow_mut().place(other).unwrap();

    let vec_val = |x: f32, y: f32, z: f32| {
        Value::Struct(std::rc::Rc::new(ow_object::value::StructValue {
            ty: vec_id,
            fields: vec![Value::Float(x), Value::Float(y), Value::Float(z)],
        }))
    };
    let before = x.vm.space.heap.committed_writes();
    // Sound distant actor region passes.
    super::after_pre_begin_play(&x.vm, a, true, &vec_val(0.0, 0.0, 0.0), &Value::None).unwrap();
    // NaN location must NOT silently skip the colliding actor via `!bounds.meets(&region)`.
    let VmError::NotYet(nan_err) =
        super::after_pre_begin_play(&x.vm, a, true, &vec_val(f32::NAN, 0.0, 0.0), &Value::None).unwrap_err()
    else {
        panic!("expected NotYet::NotPorted for NaN actor location");
    };
    assert_eq!((nan_err.missing, nan_err.record), (Missing::NotPorted, crate::world::actor_trace::RECORD));
    assert!(nan_err.what.contains(super::INVALID_BOUNDS), "{}", nan_err.what);
    // Negative cylinder radius (unsound inverted bounds) must also refuse with INVALID_BOUNDS.
    x.set(cyl, "CollisionRadius", Value::Float(-5.0));
    let VmError::NotYet(neg_err) =
        super::after_pre_begin_play(&x.vm, a, true, &vec_val(0.0, 0.0, 0.0), &Value::None).unwrap_err()
    else {
        panic!("expected NotYet::NotPorted for negative cylinder radius");
    };
    assert_eq!((neg_err.missing, neg_err.record), (Missing::NotPorted, crate::world::actor_trace::RECORD));
    assert!(neg_err.what.contains(super::INVALID_BOUNDS), "{}", neg_err.what);
    assert_eq!(x.vm.space.heap.committed_writes(), before + 1);

    // Static-array bCollideActors on another actor returns VmError::Script write-free.
    let bad_other = x.vm.space.alloc(bad_other_cls, "BadOther", None, Origin::Runtime).unwrap();
    list.borrow_mut().place(bad_other).unwrap();
    x.set(cyl, "CollisionRadius", Value::Float(10.0));
    let before_static = x.vm.space.heap.committed_writes();
    assert!(matches!(
        super::after_pre_begin_play(&x.vm, a, true, &vec_val(0.0, 0.0, 0.0), &Value::None),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.vm.space.heap.committed_writes(), before_static);
}

#[test]
fn find_touching_actors_base_direction_live_location_and_live_pawn_extent() {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
    let vec_fields = vec![
        d(&mut s, "X", PropKind::Float),
        d(&mut s, "Y", PropKind::Float),
        d(&mut s, "Z", PropKind::Float),
    ];
    let vec_id = s.classes.define_struct("Core.Object.Vector", None, vec_fields).unwrap();
    let prim_decls = vec![
        d(&mut s, "bAttached", PropKind::Bool),
        d(&mut s, "CollideActors", PropKind::Bool),
    ];
    let primitive = s.classes.define("Engine.PrimitiveComponent", Some(object), prim_decls).unwrap();
    let cyl_decls = vec![
        d(&mut s, "CollisionRadius", PropKind::Float),
        d(&mut s, "CollisionHeight", PropKind::Float),
    ];
    let cylinder = s.classes.define("Engine.CylinderComponent", Some(primitive), cyl_decls).unwrap();
    let actor_decls = vec![
        d(&mut s, "bDeleteMe", PropKind::Bool),
        d(&mut s, "bCollideActors", PropKind::Bool),
        d(&mut s, "Location", PropKind::Struct(vec_id)),
        d(&mut s, "Base", obj.clone()),
        d(&mut s, "CollisionComponent", obj.clone()),
        d(&mut s, "Components", PropKind::Array(Box::new(obj.clone()))),
        d(&mut s, "Touching", PropKind::Array(Box::new(obj.clone()))),
    ];
    let actor_cls = s.classes.define("Engine.Actor", Some(object), actor_decls).unwrap();
    let pawn_decls = vec![d(&mut s, "CylinderComponent", obj)];
    let _pawn_cls = s.classes.define("Engine.Pawn", Some(actor_cls), pawn_decls).unwrap();

    let mut x = Fx { vm: vm_of(s) };
    x.vm.add_service(crate::actors::Actors::new(actor_cls)).unwrap();
    super::install_collision(
        &mut x.vm,
        Rc::new(OneBounds(Some(Bounds { min: [500.0; 3], max: [510.0; 3] }))),
    )
    .unwrap();
    let vec_val = |vx: f32, vy: f32, vz: f32| {
        Value::Struct(Rc::new(ow_object::value::StructValue {
            ty: vec_id,
            fields: vec![Value::Float(vx), Value::Float(vy), Value::Float(vz)],
        }))
    };

    let wi = x.obj("Engine.Actor");
    let a = x.obj("Engine.Actor");
    let cyl = x.vm.space.alloc(cylinder, "Cyl", None, Origin::Runtime).unwrap();
    x.set(cyl, "CollisionRadius", Value::Float(10.0));
    x.set(cyl, "CollisionHeight", Value::Float(20.0));
    x.set(a, "CollisionComponent", Value::Object(Some(cyl)));
    x.set(a, "Location", vec_val(505.0, 505.0, 505.0));

    let other = x.obj("Engine.Actor");
    let p = x.vm.space.alloc(primitive, "P", None, Origin::Runtime).unwrap();
    x.set(p, "CollideActors", Value::Bool(true));
    x.set(other, "bCollideActors", Value::Bool(true));
    x.set(other, "CollisionComponent", Value::Object(Some(p)));

    let list = crate::actors::actors_of(&x.vm).unwrap();
    list.borrow_mut().place_world_info(wi).unwrap();
    list.borrow_mut().place(a).unwrap();
    list.borrow_mut().place(other).unwrap();

    // 1. Live `actor.Location` (505,505,505) overrides stale spawn location arg (0,0,0) -> overlap refused.
    let VmError::NotYet(overlap) =
        super::after_pre_begin_play(&x.vm, a, true, &vec_val(0.0, 0.0, 0.0), &Value::None).unwrap_err()
    else {
        panic!("expected overlap refusal from live actor.Location");
    };
    assert_eq!((overlap.missing, overlap.record), (Missing::NotPorted, super::RECORD_GAPS));

    // 2. `Base` skip is one-directional: `actor.Base == other` is NOT skipped (still overlaps and refuses).
    x.set(a, "Base", Value::Object(Some(other)));
    let VmError::NotYet(base_dir) =
        super::after_pre_begin_play(&x.vm, a, true, &vec_val(0.0, 0.0, 0.0), &Value::None).unwrap_err()
    else {
        panic!("expected overlap refusal when actor is based on other");
    };
    assert_eq!((base_dir.missing, base_dir.record), (Missing::NotPorted, super::RECORD_GAPS));

    // When `other.Base == actor`, `other` IS skipped (returns Ok(())).
    x.set(a, "Base", Value::Object(None));
    x.set(other, "Base", Value::Object(Some(a)));
    super::after_pre_begin_play(&x.vm, a, true, &vec_val(0.0, 0.0, 0.0), &Value::None).unwrap();
    x.set(other, "Base", Value::Object(None));

    // 3. Live `Engine.Pawn` does NOT use the template-only `CylinderComponent` fallback.
    let pawn = x.obj("Engine.Pawn");
    let huge_cyl = x.vm.space.alloc(cylinder, "HugeCyl", None, Origin::Runtime).unwrap();
    x.set(huge_cyl, "CollisionRadius", Value::Float(1000.0));
    x.set(huge_cyl, "CollisionHeight", Value::Float(1000.0));
    x.set(pawn, "CylinderComponent", Value::Object(Some(huge_cyl)));
    x.set(pawn, "Location", vec_val(0.0, 0.0, 0.0));
    list.borrow_mut().place(pawn).unwrap();
    // Template extent uses Pawn.CylinderComponent -> [1000, 1000, 1000].
    assert_eq!(super::extent(&x.vm, pawn).unwrap(), [1000.0, 1000.0, 1000.0]);
    // Live actor extent falls through to Actor's default rule -> [0, 0, 0], so (0,0,0) does not overlap [500..510].
    super::after_pre_begin_play(&x.vm, pawn, true, &vec_val(0.0, 0.0, 0.0), &Value::None).unwrap();

    // 4. Slotless/unloaded component on a live actor returns NotYet::NotPorted (not VmError::Script) write-free.
    let unloaded_prim = x
        .vm
        .space
        .alloc_stand_in(primitive, "UnloadedP", Origin::Resource { package: 0, index: -1 })
        .unwrap();
    x.set(pawn, "Components", Value::array(vec![Value::Object(Some(unloaded_prim))]));
    let before = x.vm.space.heap.committed_writes();
    let VmError::NotYet(unloaded_err) =
        super::after_pre_begin_play(&x.vm, pawn, true, &vec_val(0.0, 0.0, 0.0), &Value::None).unwrap_err()
    else {
        panic!("expected NotYet::NotPorted for unloaded component on live actor");
    };
    assert_eq!((unloaded_err.missing, unloaded_err.record), (Missing::NotPorted, super::RECORD_GAPS));
    assert_eq!(x.vm.space.heap.committed_writes(), before);
}

/// Pre-Sol hardening (PR #949): direct and inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) on
/// `CollisionRadius` refuse write-free with typed `NotRead` in `placement::extent` (while a clean child override
/// succeeds).
#[test]
fn pre_sol_hardening_skipped_cylinder_radius_refuses_not_read() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_core::{ObjectPath, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    static SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_placement_skip_{}_{}",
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
    let eng_pkg = {
        let mut d = Declarations::new(&["Float", "Object"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let prim = d.cls("PrimitiveComponent", obj_imp);
        d.default_object(prim, "PrimitiveComponent");
        let cyl = d.cls("CylinderComponent", prim);
        d.prop("Float", cyl, "CollisionRadius", 0);
        d.prop("Float", cyl, "CollisionHeight", 0);
        d.default_object(cyl, "CylinderComponent");
        let actor_cls = d.cls("Actor", obj_imp);
        d.prop("Object", actor_cls, "CollisionComponent", obj_imp);
        d.default_object(actor_cls, "Actor");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Type mismatch (`IntProperty` for declared `FloatProperty`) causes DefStore to skip CollisionRadius.
        arch_body.extend(d.p.tag("CollisionRadius", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend(d.p.float_tag("CollisionHeight", 25.0));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(cyl, "ArchSkippedCyl", arch_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(cyl, "ChildInheritedCyl", inh_body);
        inh.archetype = arch_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend(d.p.float_tag("CollisionRadius", 12.0));
        clean_body.extend_from_slice(&none);
        let mut clean = Export::new(cyl, "ChildCleanCyl", clean_body);
        clean.archetype = arch_idx;
        d.p.add_export_with(clean);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        std::rc::Rc::new(ow_attr::registry::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ArchSkippedCyl").unwrap()).unwrap().unwrap();
    let inherited = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildInheritedCyl").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildCleanCyl").unwrap()).unwrap().unwrap();
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let actor = vm.space.alloc(actor_cls, "ToyActor", None, Origin::Runtime).unwrap();
    let p_col = vm.space.prop(actor_cls, "CollisionComponent").unwrap();

    for (label, cyl) in [("direct skipped", direct), ("inherited skipped", inherited)] {
        vm.space.write(actor, ow_object::ids::PropAddr::scalar(p_col), Value::Object(Some(cyl))).unwrap();
        match super::extent(&vm, actor) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("CollisionRadius"), "{label}: {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
    }
    vm.space.write(actor, ow_object::ids::PropAddr::scalar(p_col), Value::Object(Some(clean))).unwrap();
    assert_eq!(super::extent(&vm, actor).unwrap(), [12.0, 12.0, 25.0]);

    let _ = std::fs::remove_dir_all(&dir);
}
