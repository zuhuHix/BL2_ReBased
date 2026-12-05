//! Tests of `WillowAIPawn.DropCombatPerch` in Off (lane IMPL-DROPCOMBATPERCH, NATIVE_DROP_COMBAT_PERCH.md section 3)
//! on invented packages with the game's class and field names (AGENTS.md rule 9). Every value is invented. AI-assisted
//! (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE_FLAGS: u32 = 0x400 | 0x20000;
const SCRIPT_FLAGS: u32 = 0x1 | 0x2 | 0x20000;

/// How `WillowAIPawn` declares the perch fields in the fixture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shape {
    /// `Role` byte, `PerchProjectile` object, `bPerchAttached` bool.
    Good,
    /// No `PerchProjectile`.
    NoProjectile,
    /// `bPerchAttached` an int.
    IntFlag,
    /// No `Role`.
    NoRole,
    /// `Role` an int.
    IntRole,
}

/// `WillowGame.upk` (invented): `WillowPawn` (`Role`, an object field `ToyLink`), `WillowAIPawn` (the perch fields as
/// `shape` says and the native `DropCombatPerch`), a script child `ToyAIPawnChild`, an invented child
/// `ToyNativeAIPawn` (listed as native by the test that needs it), `ToyPlainPawn` (a `WillowPawn` that is not an AI
/// pawn) and `ProjectileDefinition`.
fn willow(shape: Shape) -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "BoolProperty", "ByteProperty", "IntProperty", "ObjectProperty"]);
    let object = t.class("Object", 0);
    let definition = t.class("ProjectileDefinition", object);
    let pawn = t.class("WillowPawn", object);
    match shape {
        Shape::NoRole => {}
        Shape::IntRole => {
            t.prop("Int", pawn, "Role", 0, 0);
        }
        _ => {
            t.prop("Byte", pawn, "Role", 0, 0);
        }
    }
    t.prop("Object", pawn, "ToyLink", 0, object);
    let ai = t.class("WillowAIPawn", pawn);
    // Declared flag first: the class's own fields take slots in reverse declaration order, so `bPerchAttached` gets
    // the last slot (the short-slot test cuts it off).
    t.prop(if shape == Shape::IntFlag { "Int" } else { "Bool" }, ai, "bPerchAttached", 0, 0);
    if shape != Shape::NoProjectile {
        t.prop("Object", ai, "PerchProjectile", 0, definition);
    }
    let spec = FunctionSpec::new(NATIVE_FLAGS, "DropCombatPerch");
    t.function(ai, "DropCombatPerch", &[], None, &[], &spec, |_| None);
    let drop = t.p.name("DropCombatPerch");
    // `Died(Killer)`, a script stand-in for the installed one's call: it calls `DropCombatPerch` on itself by name, a
    // virtual call as the installed script makes it (review r1 of #626).
    let spec = FunctionSpec::new(SCRIPT_FLAGS, "Died");
    let killer = Param { type_ref: object, ..Param::new("Object", "Killer") };
    t.function(ai, "Died", &[killer], None, &[], &spec, |_| {
        let mut a = Asm::new();
        a.stmt().raw(&[0x1B]).i32(drop).i32(0).raw(&[0x16]);
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    t.class("ToyAIPawnChild", ai);
    t.class("ToyNativeAIPawn", ai);
    // The two listed native descendants (D2), and an invented child of each.
    let crane = t.class("WillowAICranePawn", ai);
    t.class("ToyCraneChild", crane);
    let turret = t.class("DeployableTurretActor", ai);
    t.class("ToyTurretChild", turret);
    t.class("ToyPlainPawn", pawn);
    t.p.build()
}

/// `GD_ToyPerch.upk` (invented): `Holder`, a `WillowPawn` whose `ToyLink` names `Peer`, a `WillowAIPawn` export, so
/// reading the loaded holder gives `Peer` as an unloaded store handle.
fn pawns() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let willow = t.p.add_import("Core", "Package", 0, "WillowGame");
    let pawn = t.p.add_import("Core", "Class", willow, "WillowPawn");
    let ai = t.p.add_import("Core", "Class", willow, "WillowAIPawn");
    let mut body = ow_package::testkit::ints(&[0]);
    body.extend_from_slice(&t.none);
    let peer = t.p.add_export(ai, "Peer", body);
    let mut holder = ow_package::testkit::ints(&[0]);
    holder.extend(t.p.tag("ToyLink", "ObjectProperty", &ow_package::testkit::ints(&[peer])));
    holder.extend_from_slice(&t.none);
    t.p.add_export(pawn, "Holder", holder);
    t.p.build()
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

fn fx_with(mode: ParityMode, shape: Shape) -> Fx {
    let dir = std::env::temp_dir().join(format!("ow-combat-perch-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (w, p) = (willow(shape), pawns());
    let files: [(&str, &[u8]); 2] = [("WillowGame.upk", &w), ("GD_ToyPerch.upk", &p)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    // The classes are loaded by the fixture, so no answer below is the first to load one.
    for c in ["ProjectileDefinition", "WillowPawn", "WillowAIPawn", "ToyAIPawnChild", "ToyNativeAIPawn", "ToyPlainPawn"] {
        vm.find_class(&format!("WillowGame.{c}")).unwrap();
    }
    Fx { vm, dir }
}

fn fx() -> Fx {
    fx_with(ParityMode::Off, Shape::Good)
}

impl Fx {
    fn make(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(&format!("WillowGame.{class}")).unwrap();
        self.vm.space.alloc(c, "ToyPawn", None, Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    /// A pawn of `class` with `Role`, `PerchProjectile` (a fresh definition when set) and `bPerchAttached` as given.
    fn pawn(&mut self, class: &str, role: u8, projectile: bool, attached: bool) -> ObjRef {
        let pawn = self.make(class);
        self.set(pawn, "Role", Value::Byte(role));
        if projectile {
            let d = self.make("ProjectileDefinition");
            self.set(pawn, "PerchProjectile", Value::Object(Some(d)));
        }
        self.set(pawn, "bPerchAttached", Value::Bool(attached));
        pawn
    }

    /// Cuts `pawn`'s slot vector just before `bPerchAttached`'s slot, after checking that `Role`'s and
    /// `PerchProjectile`'s slots come before it, so only the flag (and what follows it) is missing.
    fn short_of_attached(&mut self, pawn: ObjRef) {
        let space = &self.vm.space;
        let class = space.heap.get(pawn).unwrap().class;
        let slot = |name: &str| space.classes.resolve(class, PropAddr::scalar(space.prop(class, name).unwrap())).unwrap();
        let attached = slot("bPerchAttached");
        assert!(slot("Role") < attached && slot("PerchProjectile") < attached, "the fixture's slot order");
        self.vm.space.heap.get_mut(pawn).unwrap().slots.truncate(attached);
    }

    /// #518's three counters.
    fn counters(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), (self.vm.defs.load_transitions() + self.vm.class_code_loads()), self.vm.rng.draws())
    }

    /// The answer for `pawn` must be nothing, with the counters unchanged.
    fn nothing(&mut self, pawn: ObjRef, label: &str) {
        let before = self.counters();
        drop_combat_perch(&mut self.vm, pawn).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(self.counters(), before, "{label}: nothing written, loaded or drawn");
    }

    /// The answer for `pawn` must be `NotYet { NotRead }` containing `what`, with the counters unchanged.
    fn refuses_with(&mut self, pawn: ObjRef, native: &[&str], what: &str) {
        let before = self.counters();
        match drop_combat_perch_with(&mut self.vm, pawn, native) {
            Err(VmError::NotYet(n)) => {
                assert_eq!((n.missing, n.record), (Missing::NotRead, RECORD_PERCH), "{n}");
                assert!(n.what.contains(what), "{n}");
            }
            other => panic!("expected the NotYet {what:?}, got {other:?}"),
        }
        assert_eq!(self.counters(), before, "a refusal writes, loads and draws nothing");
    }

    fn refuses(&mut self, pawn: ObjRef, what: &str) {
        self.refuses_with(pawn, &[], what);
    }

    /// D3 without opt-in [`HeadlessPerchDropVisuals`] refuses with `NotYet { NotPorted }`, zero writes/loads/draws.
    fn refuses_d3_default_off(&mut self, pawn: ObjRef) {
        let before = self.counters();
        match drop_combat_perch(&mut self.vm, pawn) {
            Err(VmError::NotYet(n)) => {
                assert_eq!((n.missing, n.record), (Missing::NotPorted, RECORD_POOL_PERCH_CLOSURES), "{n}");
                assert!(n.what.contains("HeadlessPerchDropVisuals"), "{n}");
            }
            other => panic!("expected D3 NotPorted refusal, got {other:?}"),
        }
        assert_eq!(self.counters(), before, "a refusal writes, loads and draws nothing");
    }
}

fn script_error(r: Result<(), VmError>, wanted: &str) {
    match r {
        Err(VmError::Script { message, .. }) => assert!(message.contains(wanted), "{message}"),
        other => panic!("expected a script error naming {wanted}, got {other:?}"),
    }
}

/// Test 1, the slice shape: `Role` 3, `PerchProjectile` None and `bPerchAttached` clear give nothing, through the bound
/// native too.
#[test]
fn the_slice_shape_does_nothing() {
    let mut x = fx();
    register(&mut x.vm).unwrap();
    let pawn = x.pawn("WillowAIPawn", 3, false, false);
    x.nothing(pawn, "slice");
    let f = x.vm.find_function(DROP_COMBAT_PERCH).unwrap();
    let before = x.counters();
    assert_eq!(x.vm.call(f, Some(pawn), vec![]).unwrap().ret, Value::None);
    assert_eq!(x.counters(), before);
}

/// Test 2: each guard failing alone answers nothing.
#[test]
fn each_failing_guard_alone_does_nothing() {
    let mut x = fx();
    for (label, role, projectile, attached) in
        [("Role 2", 2, true, true), ("no projectile", 3, false, true), ("flag clear", 3, true, false)]
    {
        let pawn = x.pawn("WillowAIPawn", role, projectile, attached);
        x.nothing(pawn, label);
    }
}

/// Test 3: all three holding is D3, refusing `NotPorted` without opt-in `HeadlessPerchDropVisuals`, nothing written.
#[test]
fn the_drop_itself_is_d3() {
    let mut x = fx();
    let pawn = x.pawn("WillowAIPawn", 3, true, true);
    x.refuses_d3_default_off(pawn);
}

/// Test 4: a script-only child takes the rule (nothing, then D3); an invented native child passed in `native` is D2.
#[test]
fn a_script_child_takes_the_rule_and_a_native_child_is_d2() {
    let mut x = fx();
    let child = x.pawn("ToyAIPawnChild", 3, false, false);
    x.nothing(child, "script child");
    let child = x.pawn("ToyAIPawnChild", 3, true, true);
    x.refuses_d3_default_off(child);
    let native = x.pawn("ToyNativeAIPawn", 3, false, false);
    x.refuses_with(native, &["WillowGame.ToyNativeAIPawn"], "the perch rule of WillowGame.ToyNativeAIPawn");
    assert_eq!(
        NATIVE_AI_PAWN_DESCENDANTS,
        ["WillowGame.WillowAICranePawn", "WillowGame.DeployableTurretActor"],
        "the list carried with the binding"
    );
}

/// Test 9 (D2 closure, NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md §3.2): `WillowAICranePawn` and `DeployableTurretActor`,
/// and their children, inherit `WillowAIPawn.DropCombatPerch` unchanged — unperched does nothing, perched reaches D3.
#[test]
fn the_listed_native_descendants_are_d2() {
    let mut x = fx();
    for class in ["WillowAICranePawn", "ToyCraneChild", "DeployableTurretActor", "ToyTurretChild"] {
        let unperched = x.pawn(class, 3, false, false);
        x.nothing(unperched, class);
        let perched = x.pawn(class, 3, true, true);
        x.refuses_d3_default_off(perched);
        // Explicitly listing them in `drop_combat_perch_with` still exercises the D2 guard.
        x.refuses_with(perched, &NATIVE_AI_PAWN_DESCENDANTS, &format!("the perch rule of WillowGame.{class} (its virtual was not read)"));
    }
}

/// Test 5: a receiver outside `WillowAIPawn` (a plain `WillowPawn` subclass) is a `VmError::Script`; so is a call with
/// no receiver.
#[test]
fn a_receiver_outside_willow_ai_pawn_is_a_script_error() {
    let mut x = fx();
    let plain = x.make("ToyPlainPawn");
    script_error(drop_combat_perch(&mut x.vm, plain), "is not a WillowAIPawn");
    register(&mut x.vm).unwrap();
    let f = x.vm.find_function(DROP_COMBAT_PERCH).unwrap();
    assert!(matches!(x.vm.call(f, None, vec![]), Err(VmError::Script { .. })));
}

/// Test 6: an unloaded handle and a slotless stand-in are D1, each with its own text, nothing loaded.
#[test]
fn an_unresident_pawn_is_d1() {
    let mut x = fx();
    let path = ObjectPath::parse("GD_ToyPerch.Holder").unwrap();
    let holder = x.vm.defs.find(&mut x.vm.space, &path).unwrap().unwrap();
    let class = x.vm.space.heap.get(holder).unwrap().class;
    let p = x.vm.space.prop(class, "ToyLink").unwrap();
    let Value::Object(Some(peer)) = x.vm.space.read(holder, PropAddr::scalar(p)).unwrap().clone() else {
        panic!("the holder names its peer")
    };
    assert!(x.vm.defs.is_unloaded(&x.vm.space, peer));
    x.refuses(peer, "the pawn WillowGame.WillowAIPawn Peer is an unloaded handle (a load is a write)");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, peer), "still unloaded");
    let ai = x.vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let stand_in = x.vm.space.alloc_stand_in(ai, "ToyStandIn", Origin::Resource { package: 0, index: -1 }).unwrap();
    x.refuses(stand_in, "the pawn WillowGame.WillowAIPawn ToyStandIn is a stand-in with no properties (an object the store cannot load)");
}

/// Test 7: a missing `PerchProjectile`, a non-bool `bPerchAttached`, and a missing or non-byte `Role` are a
/// `VmError::Script` each.
#[test]
fn malformed_perch_fields_are_script_errors() {
    for (shape, wanted) in [
        (Shape::NoProjectile, "PerchProjectile is not declared"),
        (Shape::IntFlag, "bPerchAttached is not a bool"),
        (Shape::NoRole, "Role is not declared"),
        (Shape::IntRole, "Role is not a byte"),
    ] {
        let mut x = fx_with(ParityMode::Off, shape);
        let pawn = x.make("WillowAIPawn");
        let before = x.counters();
        script_error(drop_combat_perch(&mut x.vm, pawn), wanted);
        assert_eq!(x.counters(), before, "{shape:?}");
    }
}

/// Test 8: a key bound first keeps its binding, and a keep-existing bind after the pack keeps the pack's; under
/// Reference nothing new is bound.
#[test]
fn both_registration_orders_and_reference() {
    let mut x = fx();
    let f = x.vm.find_function(DROP_COMBAT_PERCH).unwrap();
    let key = x.vm.function(f).unwrap().native_key.clone().unwrap();
    x.vm.register_native(&key, Rc::new(|_c: &mut NativeCall<'_>| Ok(Value::Int(7)))).unwrap();
    register(&mut x.vm).unwrap();
    let pawn = x.pawn("WillowAIPawn", 3, true, true);
    assert_eq!(x.vm.call(f, Some(pawn), vec![]).unwrap().ret, Value::Int(7), "kept");

    let mut x = fx();
    register(&mut x.vm).unwrap();
    super::super::bind_fn(&mut x.vm, DROP_COMBAT_PERCH, |_c| Ok(Value::Int(7))).unwrap();
    let pawn = x.pawn("WillowAIPawn", 3, true, true);
    let f = x.vm.find_function(DROP_COMBAT_PERCH).unwrap();
    assert!(
        matches!(x.vm.call(f, Some(pawn), vec![]), Err(VmError::NotYet(ref n)) if n.what == PERCH_DROP_VISUALS_REFUSAL),
        "the rule kept"
    );

    let mut x = fx_with(ParityMode::Reference, Shape::Good);
    register(&mut x.vm).unwrap();
    let f = x.vm.find_function(DROP_COMBAT_PERCH).unwrap();
    assert!(!x.vm.is_bound(f), "unbound under Reference");
    assert!(enable_headless_perch_drop_visuals(&mut x.vm).is_err(), "R1 setting refused in Reference");
}

/// Test 10, the death path: `Died` reaches the rule in Off (review r1 of #620): `death.rs` binds `DropCombatPerch` as a presentation no-op under
/// Reference only, so in Off a perched pawn's `Died` reaches D3 and the slice shape's `Died` does nothing, whichever of
/// the two packs registers first. Under Reference the no-op answers, perched or not.
#[test]
fn died_reaches_the_rule_in_off_and_the_no_op_in_reference() {
    let died = "WillowGame.WillowAIPawn.Died";
    for death_first in [false, true] {
        let mut x = fx();
        if death_first {
            crate::death::register(&mut x.vm).unwrap();
            register(&mut x.vm).unwrap();
        } else {
            register(&mut x.vm).unwrap();
            crate::death::register(&mut x.vm).unwrap();
        }
        let f = x.vm.find_function(died).unwrap();
        let perched = x.pawn("WillowAIPawn", 3, true, true);
        let before = x.counters();
        match x.vm.call(f, Some(perched), vec![Value::Object(None)]) {
            Err(VmError::NotYet(n)) => assert!(n.what.contains("HeadlessPerchDropVisuals"), "death first {death_first}: {n}"),
            other => panic!("death first {death_first}: expected D3, got {other:?}"),
        }
        assert_eq!(x.counters(), before, "death first {death_first}: #518's counters");
        let slice = x.pawn("WillowAIPawn", 3, false, false);
        x.vm.call(f, Some(slice), vec![Value::Object(None)]).unwrap();
    }
    let mut x = fx_with(ParityMode::Reference, Shape::Good);
    crate::death::register(&mut x.vm).unwrap();
    register(&mut x.vm).unwrap();
    let f = x.vm.find_function(died).unwrap();
    let perched = x.pawn("WillowAIPawn", 3, true, true);
    x.vm.call(f, Some(perched), vec![Value::Object(None)]).unwrap();
}

/// Review r1 of #626: the declarations are checked first, then the slots are read in the guard's order. A pawn with
/// `Role` 2 whose slot vector is short of `bPerchAttached` answers nothing, because the first guard decides and the
/// missing slot is never read; with `Role` 3 and a set projectile the missing slot is reached and is a heap error.
#[test]
fn the_first_failing_guard_answers_before_a_later_slot_is_read() {
    let mut x = fx();
    for (role, projectile) in [(2, true), (3, false)] {
        let pawn = x.pawn("WillowAIPawn", role, projectile, true);
        x.short_of_attached(pawn);
        x.nothing(pawn, "short of bPerchAttached");
    }
    let pawn = x.pawn("WillowAIPawn", 3, true, true);
    x.short_of_attached(pawn);
    assert!(matches!(drop_combat_perch(&mut x.vm, pawn), Err(VmError::Heap(_))), "the missing slot, once reached");
}

/// Review r1 of #626: a freed receiver is an invalid receiver, a `VmError::Script` naming the native, with #518's
/// counters unchanged.
#[test]
fn a_freed_receiver_is_a_script_error() {
    let mut x = fx();
    let pawn = x.pawn("WillowAIPawn", 3, true, true);
    x.vm.space.free(pawn).unwrap();
    let before = x.counters();
    script_error(drop_combat_perch(&mut x.vm, pawn), "WillowAIPawn.DropCombatPerch: the receiver is not a live object");
    assert_eq!(x.counters(), before);
}

/// D3 closure tests (NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md §3.3, hub ruling R1) on a synthetic world with full
/// actor/projectile schema.
mod d3_tests {
    use super::*;
    use crate::hit::access;
    use ow_balance::types::*;
    use ow_package::testkit::reflect::toy_struct;
    use ow_world::world::{BalanceState, World};

    fn engine_d3() -> Vec<u8> {
        let mut t = ScriptToy::with_imports(&[
            "Class", "Function", "BoolProperty", "ByteProperty", "IntProperty", "FloatProperty",
            "NameProperty", "ObjectProperty", "ClassProperty", "StructProperty", "ScriptStruct", "ArrayProperty",
        ]);
        let object = t.class("Object", 0);
        let vec_ty = toy_struct(&mut t, object, "Vector", None);
        for axis in ["X", "Y", "Z"] {
            t.prop("Float", vec_ty, axis, 0, 0);
        }
        let rot_ty = toy_struct(&mut t, object, "Rotator", None);
        for axis in ["Pitch", "Yaw", "Roll"] {
            t.prop("Int", rot_ty, axis, 0, 0);
        }
        let actor = t.class("Actor", object);
        t.prop("Byte", actor, "Role", 0, 0);
        t.prop("Byte", actor, "Physics", 0, 0);
        t.prop("Bool", actor, "bStatic", 0, 0);
        t.prop("Bool", actor, "bNoDelete", 0, 0);
        t.prop("Bool", actor, "bCollideWorld", 0, 0);
        t.prop("Bool", actor, "bCollideWhenPlacing", 0, 0);
        t.prop("Bool", actor, "bCollideActors", 0, 0);
        t.prop("Bool", actor, "bShouldBaseAtStartup", 0, 0);
        t.prop("Float", actor, "CreationTime", 0, 0);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "Instigator", 0, actor);
        t.prop("Object", actor, "WorldInfo", 0, actor);
        t.prop("Object", actor, "Base", 0, actor);
        t.prop("Object", actor, "CollisionComponent", 0, object);
        ow_package::testkit::reflect::toy_array_of(&mut t, actor, "Components", "Object", object);
        ow_package::testkit::reflect::toy_array_of(&mut t, actor, "AllComponents", "Object", object);
        t.prop("Struct", actor, "Location", 0, vec_ty);
        t.prop("Struct", actor, "Rotation", 0, rot_ty);
        t.prop("Struct", actor, "Velocity", 0, vec_ty);
        t.prop("Struct", actor, "Acceleration", 0, vec_ty);
        let world_info = t.class("WorldInfo", actor);
        t.prop("Byte", world_info, "NetMode", 0, 0);
        t.prop("Float", world_info, "TimeSeconds", 0, 0);
        t.p.build()
    }

    fn willow_d3() -> Vec<u8> {
        let mut t = ScriptToy::with_imports(&[
            "Class", "Function", "BoolProperty", "ByteProperty", "IntProperty", "FloatProperty",
            "NameProperty", "ObjectProperty", "ClassProperty", "StructProperty", "ScriptStruct", "ArrayProperty",
        ]);
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", engine, "Object");
        let actor = t.p.add_import("Core", "Class", engine, "Actor");
        let def = t.class("ProjectileDefinition", object);
        t.prop_tail("Class", def, "ProjectileClass", 0, &ow_package::testkit::ints(&[actor, actor]));
        let proj = t.class("WillowProjectile", actor);
        t.prop("Object", proj, "Definition", 0, def);
        t.prop("Int", proj, "ExpLevel", 0, 0);
        t.prop("Float", proj, "AccelRate", 0, 0);
        let pawn = t.class("WillowPawn", actor);
        t.prop("Object", pawn, "Mesh", 0, object);
        let ai = t.class("WillowAIPawn", pawn);
        let ps = toy_struct(&mut t, ai, "PerchStateData", None);
        t.prop("Name", ps, "AttachmentName", 0, 0);
        t.prop("Struct", ai, "PerchState", 0, ps);
        t.prop("Bool", ai, "bPerchAttached", 0, 0);
        t.prop("Object", ai, "PerchProjectile", 0, def);
        t.prop("Int", ai, "ExpLevel", 0, 0);
        let spec = FunctionSpec::new(NATIVE_FLAGS, "DropCombatPerch");
        t.function(ai, "DropCombatPerch", &[], None, &[], &spec, |_| None);
        t.class("WillowAICranePawn", ai);
        t.class("DeployableTurretActor", ai);
        t.p.build()
    }

    struct D3Fx {
        world: World,
        dir: PathBuf,
    }
    impl Drop for D3Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl D3Fx {
        fn new(mode: ParityMode) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "ow-combat-perch-d3-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let (e, w) = (engine_d3(), willow_d3());
            let defs = DefStore::from_synthetic(
                &dir,
                &[("Engine.upk", &e), ("WillowGame.upk", &w)],
                IdentityPolicy::FirstInScanOrder,
                mode,
            )
            .unwrap();
            let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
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
            let mut world = World::new(vm, BalanceState::new(snapshot), &[&crate::hit::Pack]).unwrap();
            let wi_cls = world.vm.find_class("Engine.WorldInfo").unwrap();
            let wi = ow_vm::interp::instantiate_from_defaults(&mut world.vm, wi_cls).unwrap();
            world.actors().borrow_mut().place_world_info(wi).unwrap();
            for c in [
                "WillowGame.ProjectileDefinition",
                "WillowGame.WillowProjectile",
                "WillowGame.WillowAIPawn",
                "WillowGame.WillowAICranePawn",
                "WillowGame.DeployableTurretActor",
            ] {
                world.vm.find_class(c).unwrap();
            }
            Self { world, dir }
        }

        fn make(&mut self, path: &str) -> ObjRef {
            let c = self.world.vm.find_class(path).unwrap();
            ow_vm::interp::instantiate_from_defaults(&mut self.world.vm, c).unwrap()
        }

        fn set(&mut self, o: ObjRef, name: &str, v: Value) {
            let c = self.world.vm.space.heap.get(o).unwrap().class;
            let p = self.world.vm.space.prop(c, name).unwrap();
            self.world.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
        }

        fn get(&self, o: ObjRef, name: &str) -> Value {
            let c = self.world.vm.space.heap.get(o).unwrap().class;
            let p = self.world.vm.space.prop(c, name).unwrap();
            self.world.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
        }

        fn vec3(&self, x: f32, y: f32, z: f32) -> Value {
            let ty = self.world.vm.space.classes.struct_by_path("Engine.Object.Vector").unwrap();
            make_vector(&self.world.vm.space, ty, [x, y, z], "test").unwrap()
        }

        fn rot3(&self, p: i32, y: i32, r: i32) -> Value {
            let ty = self.world.vm.space.classes.struct_by_path("Engine.Object.Rotator").unwrap();
            make_rotator(&self.world.vm.space, ty, [p, y, r], "test").unwrap()
        }

        fn setup_perched(&mut self, class: &str, with_mesh: bool, with_proj_class: bool, exp_level: i32, yaw: i32) -> (ObjRef, ObjRef) {
            let pawn = self.make(class);
            let def = self.make("WillowGame.ProjectileDefinition");
            if with_proj_class {
                let pc = self.world.vm.find_class("WillowGame.WillowProjectile").unwrap();
                self.set(def, "ProjectileClass", Value::Class(Some(pc)));
            }
            self.set(pawn, "Role", Value::Byte(ROLE_AUTHORITY));
            self.set(pawn, "PerchProjectile", Value::Object(Some(def)));
            self.set(pawn, "bPerchAttached", Value::Bool(true));
            self.set(pawn, "ExpLevel", Value::Int(exp_level));
            let loc = self.vec3(10.0, 20.0, 30.0);
            let rot = self.rot3(0, yaw, 0);
            self.set(pawn, "Location", loc);
            self.set(pawn, "Rotation", rot);
            let rock_name = self.world.vm.space.names.intern("CombatPerchRock");
            let mut ps = self.get(pawn, "PerchState");
            assert!(access::set_field(&self.world.vm, &mut ps, "AttachmentName", Value::Name(rock_name)));
            self.set(pawn, "PerchState", ps);
            if with_mesh {
                let mesh = self.make("Engine.Object");
                self.set(pawn, "Mesh", Value::Object(Some(mesh)));
            }
            (pawn, def)
        }
    }

    #[test]
    fn d3_spawns_clears_and_launches_at_100_uu_s_for_ai_crane_and_turret() {
        for class in [
            "WillowGame.WillowAIPawn",
            "WillowGame.WillowAICranePawn",
            "WillowGame.DeployableTurretActor",
        ] {
            let mut x = D3Fx::new(ParityMode::Off);
            enable_headless_perch_drop_visuals(&mut x.world.vm).unwrap();
            // Yaw = 16384 (+90 deg -> +Y axis): forward = (0, 1, 0), velocity = (0, 100, 0).
            let (pawn, def) = x.setup_perched(class, true, true, 7, 16384);
            let before_count = x.world.actors().borrow().list().len();
            drop_combat_perch(&mut x.world.vm, pawn).unwrap();
            let actors: Vec<ObjRef> = x.world.actors().borrow().list().to_vec();
            assert_eq!(actors.len(), before_count + 1, "{class}: spawned 1 projectile");
            let proj = *actors.last().unwrap();
            // Pawn state updated.
            let ps = x.get(pawn, "PerchState");
            let attach = access::field(&x.world.vm, &ps, "AttachmentName").unwrap();
            assert_eq!(attach, Value::Name(x.world.vm.space.names.find("None").unwrap()), "{class}: AttachmentName cleared");
            assert_eq!(x.get(pawn, "bPerchAttached"), Value::Bool(false), "{class}: bPerchAttached cleared with Mesh != None");
            assert_eq!(x.get(pawn, "PerchProjectile"), Value::Object(None), "{class}: PerchProjectile cleared");
            // Projectile initialized and launched at 100 uu/s along +Y.
            assert_eq!(x.get(proj, "Definition"), Value::Object(Some(def)));
            assert_eq!(x.get(proj, "ExpLevel"), Value::Int(7));
            assert_eq!(x.get(proj, "Owner"), Value::Object(None));
            assert_eq!(x.get(proj, "Instigator"), Value::Object(None));
            let loc = read_vector_finite(&x.world.vm.space, &x.get(proj, "Location"), "test", "Location").unwrap();
            assert_eq!(loc, [10.0, 20.0, 30.0]);
            let vel = read_vector_finite(&x.world.vm.space, &x.get(proj, "Velocity"), "test", "Velocity").unwrap();
            assert!(vel[0].abs() < 1e-4 && (vel[1] - 100.0).abs() < 1e-4 && vel[2].abs() < 1e-4, "{class}: vel={vel:?}");
            let rot = read_rotator(&x.world.vm.space, &x.get(proj, "Rotation"), "test", "Rotation").unwrap();
            assert_eq!(rot, [0, 16384, 0], "{class}: facing rotation");
            assert!(
                x.world.vm.log.iter().any(|l| l == PERCH_DROP_VISUALS_HEADLESS_LINE),
                "{class}: logged R1 harness input"
            );
        }
    }

    #[test]
    fn d3_mesh_none_leaves_b_perch_attached_true_and_clamps_gamestage_to_1() {
        let mut x = D3Fx::new(ParityMode::Off);
        enable_headless_perch_drop_visuals(&mut x.world.vm).unwrap();
        let (pawn, _def) = x.setup_perched("WillowGame.WillowAIPawn", false, true, 0, 0);
        drop_combat_perch(&mut x.world.vm, pawn).unwrap();
        let proj = *x.world.actors().borrow().list().last().unwrap();
        assert_eq!(x.get(pawn, "bPerchAttached"), Value::Bool(true), "Mesh == None leaves bPerchAttached unchanged");
        let ps = x.get(pawn, "PerchState");
        let attach = access::field(&x.world.vm, &ps, "AttachmentName").unwrap();
        assert_eq!(attach, Value::Name(x.world.vm.space.names.find("None").unwrap()));
        assert_eq!(x.get(pawn, "PerchProjectile"), Value::Object(None));
        assert_eq!(x.get(proj, "ExpLevel"), Value::Int(1), "ExpLevel 0 clamped to 1");
    }

    #[test]
    fn d3_null_projectile_class_returns_without_modifying_pawn() {
        let mut x = D3Fx::new(ParityMode::Off);
        enable_headless_perch_drop_visuals(&mut x.world.vm).unwrap();
        let (pawn, def) = x.setup_perched("WillowGame.WillowAIPawn", true, false, 5, 0);
        let before_writes = x.world.vm.space.heap.committed_writes();
        let before_actors = x.world.actors().borrow().list().len();
        drop_combat_perch(&mut x.world.vm, pawn).unwrap();
        assert_eq!(x.world.vm.space.heap.committed_writes(), before_writes, "zero writes on null ProjectileClass");
        assert_eq!(x.world.actors().borrow().list().len(), before_actors);
        assert_eq!(x.get(pawn, "bPerchAttached"), Value::Bool(true));
        assert_eq!(x.get(pawn, "PerchProjectile"), Value::Object(Some(def)));
    }

    #[test]
    fn d3_acceleration_scales_along_facing_and_rigid_body_collision_refuses_layer_absent() {
        let mut x = D3Fx::new(ParityMode::Off);
        enable_headless_perch_drop_visuals(&mut x.world.vm).unwrap();
        let proj_cdo = x.world.vm.defs.class_default(&mut x.world.vm.space, "WillowGame.WillowProjectile").unwrap();
        x.set(proj_cdo, "AccelRate", Value::Float(50.0));
        let (pawn, _def) = x.setup_perched("WillowGame.WillowAIPawn", true, true, 3, 0);
        drop_combat_perch(&mut x.world.vm, pawn).unwrap();
        let proj = *x.world.actors().borrow().list().last().unwrap();
        let accel = read_vector_finite(&x.world.vm.space, &x.get(proj, "Acceleration"), "test", "Acceleration").unwrap();
        assert!((accel[0] - 50.0).abs() < 1e-4 && accel[1].abs() < 1e-4 && accel[2].abs() < 1e-4, "accel={accel:?}");

        // PHYS_RigidBody (10) with CollisionComponent != None refuses with LayerAbsent (partial writes after spawn).
        let col = x.make("Engine.Object");
        x.set(proj_cdo, "Physics", Value::Byte(PHYS_RIGID_BODY));
        x.set(proj_cdo, "CollisionComponent", Value::Object(Some(col)));
        let (pawn2, _def2) = x.setup_perched("WillowGame.WillowAIPawn", true, true, 3, 0);
        let err = drop_combat_perch(&mut x.world.vm, pawn2).unwrap_err();
        match err {
            VmError::NotYet(n) => {
                assert!(matches!(n.missing, Missing::LayerAbsent { .. }), "{n:?}");
                assert!(n.what.starts_with("stopped after partial writes: "), "{}", n.what);
            }
            other => panic!("expected LayerAbsent, got {other:?}"),
        }
    }

    #[test]
    fn d3_stale_world_info_propagates_heap_error_with_zero_writes() {
        let mut x = D3Fx::new(ParityMode::Off);
        enable_headless_perch_drop_visuals(&mut x.world.vm).unwrap();
        let (pawn, def) = x.setup_perched("WillowGame.WillowAIPawn", true, true, 5, 0);
        let wi = x.world.actors().borrow().world_info().unwrap();
        x.world.vm.space.free(wi).unwrap();
        let before_writes = x.world.vm.space.heap.committed_writes();
        let err = drop_combat_perch(&mut x.world.vm, pawn).unwrap_err();
        assert!(
            matches!(err, VmError::Heap(ow_object::heap::HeapError::Stale(o)) if o == wi),
            "expected HeapError::Stale for freed WorldInfo, got {err:?}"
        );
        assert_eq!(x.world.vm.space.heap.committed_writes(), before_writes, "zero writes on stale WorldInfo");
        assert_eq!(x.get(pawn, "bPerchAttached"), Value::Bool(true));
        assert_eq!(x.get(pawn, "PerchProjectile"), Value::Object(Some(def)));
    }
}
