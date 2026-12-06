//! Tests of `InitializePickupForRBPhysics` in Off (lane IMPL-PICKUP-RB) on three invented packages built with
//! `ow_package::testkit` (AGENTS.md rule 9). `Engine` has the actor, the components, the two enums (in orders unlike
//! the game's, so a rule that used a constant would fail), the inventory, its definition and a holder whose load makes
//! an unloaded definition handle; `GearboxFramework` the globals definition's base; `WillowGame` the weapon, the
//! pickup with its native, the globals and the globals definition. Every value is invented. AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::PropAddr;
use ow_object::value::StructValue;
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_package::testkit::reflect::toy_struct;
use ow_vm::api::StubPolicy;

use super::*;
use crate::attach_mesh::{INIT_RB_PHYSICS, REATTACH_OWNER, REATTACH_SCENE, RECORD, register};

const NATIVE: u32 = 0x400 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);
const RB_FN: &str = "WillowGame.WillowPickup.InitializePickupForRBPhysics";

const IMPORTS: [&str; 11] = [
    "FloatAttributeProperty",
    "Class",
    "Function",
    "ScriptStruct",
    "Enum",
    "ObjectProperty",
    "BoolProperty",
    "IntProperty",
    "FloatProperty",
    "StructProperty",
    "ByteProperty",
];

/// The container's bits: the nine the native sets or clears, and `Pawn`, which it keeps.
const BITS: [&str; 10] = [
    "Default",
    "Pawn",
    "WillowPickup",
    "DeadPawn",
    "GameplayPhysics",
    "EffectPhysics",
    "TossedItems",
    "TossedItemsPlayerVehicle",
    "TossedItemsEnemyVehicle",
    "TossedItemsPlayerVehicleEnemyVehicle",
];

fn toy_enum(t: &mut ScriptToy, owner: i32, name: &str, values: &[&str]) -> i32 {
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    payload.extend(ints(&[0, values.len() as i32]));
    for v in values {
        let bytes = t.p.fname(v, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut e = Export::new(t.import("Enum"), name, payload);
    e.outer = owner;
    t.p.add_export_with(e)
}

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }
    let pointer = toy_struct(&mut t, object, "Pointer", None);
    t.prop("Int", pointer, "Dummy", 0, 0);
    let actor = t.class("Actor", object);
    let physics = toy_enum(&mut t, actor, "EPhysics", &["PHYS_None", "PHYS_RigidBody", "PHYS_Falling"]);
    t.prop("Byte", actor, "Physics", 0, physics);
    for b in ["bDeleteMe", "bStatic", "bTickIsDisabled"] {
        t.prop("Bool", actor, b, 0, 0);
    }
    t.prop("Object", actor, "CollisionComponent", 0, object);
    let component = t.class("ActorComponent", object);
    let primitive = t.class("PrimitiveComponent", component);
    let channel = toy_enum(&mut t, primitive, "ERBCollisionChannel", &["RBCC_Default", "RBCC_Pawn", "RBCC_WillowPickup"]);
    let container = toy_struct(&mut t, primitive, "RBCollisionChannelContainer", None);
    for b in BITS {
        t.prop("Bool", container, b, 0, 0);
    }
    t.prop("Struct", primitive, "Scale3D", 0, vector);
    for b in ["BlockRigidBody", "CollideActors", "BlockActors", "bNotifyRigidBodyCollision"] {
        t.prop("Bool", primitive, b, 0, 0);
    }
    t.prop("Byte", primitive, "ScriptRigidBodyCollisionThresholdCompiled", 0, 0);
    t.prop("Byte", primitive, "RBChannel", 0, channel);
    t.prop("Struct", primitive, "RBCollideWithChannels", 0, container);
    let asset = t.class("PhysicsAsset", object);
    let mesh = t.class("SkeletalMeshComponent", primitive);
    t.prop("Float", mesh, "PhysicsWeight", 0, 0);
    t.prop("Object", mesh, "PhysicsAsset", 0, asset);
    t.prop("Bool", mesh, "bHasPhysicsAssetInstance", 0, 0);
    // The deferred reattach's fields, only on this subclass: plain SkeletalMeshComponent lacks them (item 3).
    let toy_mesh = t.class("ToyMesh", mesh);
    t.prop("Struct", toy_mesh, "Scene", 0, pointer);
    t.prop("Object", toy_mesh, "Owner", 0, actor);
    t.prop("Bool", toy_mesh, "bNeedsReattach", 0, 0);
    // An owned mesh with the reattach's owner fields and no Scene, which only the ownerless path reads (#625 r2,
    // item 2).
    let owned = t.class("ToyOwnedMesh", mesh);
    t.prop("Object", owned, "Owner", 0, actor);
    t.prop("Bool", owned, "bNeedsReattach", 0, 0);
    // A mesh whose PhysicsWeight is a plain FloatAttribute, shadowing the parent's float (#625 r2, item 1).
    let attr_mesh = t.class("ToyAttrWeightMesh", toy_mesh);
    t.prop("FloatAttribute", attr_mesh, "PhysicsWeight", ow_object::layout::PropertyDecl::PLAIN_ATTRIBUTE, 0);
    // A plain primitive whose `BlockActors` is declared an int, shadowing the parent's bool (#625 r1, item 2).
    let bad_primitive = t.class("ToyBadPrimitive", primitive);
    t.prop("Int", bad_primitive, "BlockActors", 0, 0);
    t.class("WillowInventory", actor);
    let definition = t.class("WillowInventoryDefinition", object);
    t.prop("Object", definition, "PhysicsAsset", 0, asset);
    let holder = t.class("ToyHolder", object);
    t.prop("Object", holder, "Target", 0, definition);
    let target = t.p.add_export(definition, "ToyDefinition", {
        let mut p = ints(&[0]);
        p.extend_from_slice(&t.none);
        p
    });
    let mut h = ints(&[0]);
    h.extend(t.p.object_tag("Target", target));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolderObject", h);
    t.build()
}

fn gearbox() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let core = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", core, "Object");
    t.class("GearboxGlobalsDefinition", object);
    t.build()
}

fn willow_game() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let inventory = t.p.add_import("Core", "Class", engine, "WillowInventory");
    let definition = t.p.add_import("Core", "Class", engine, "WillowInventoryDefinition");
    let vector = t.p.add_import("Core", "ScriptStruct", object, "Vector");
    let rotator = t.p.add_import("Core", "ScriptStruct", object, "Rotator");
    let gearbox = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gbx_definition = t.p.add_import("Core", "Class", gearbox, "GearboxGlobalsDefinition");
    let weapon = t.class("WillowWeapon", inventory);
    let data = toy_struct(&mut t, weapon, "WeaponDefinitionData", None);
    t.prop("Object", data, "WeaponTypeDefinition", 0, object);
    t.prop("Struct", weapon, "DefinitionData", 0, data);
    let item = t.class("WillowItem", inventory);
    let item_data = toy_struct(&mut t, item, "ItemDefinitionData", None);
    t.prop("Object", item_data, "ItemDefinition", 0, object);
    t.prop("Struct", item, "DefinitionData", 0, item_data);
    let weapon_type = t.class("WeaponTypeDefinition", definition);
    // An export whose `PhysicsAsset` tag has the wrong type (`IntProperty` for `ObjectProperty`) so `DefStore`
    // skips it, plus an archetype child that inherits the skip via `DefStore::is_skipped_or_inherited`.
    let mut skipped_def = ints(&[0]);
    skipped_def.extend(t.p.int_tag("PhysicsAsset", 7));
    skipped_def.extend_from_slice(&t.none);
    let skipped_arch = t.p.add_export(weapon_type, "SkippedPhysicsDef", skipped_def);
    let mut inh_body = ints(&[0]);
    inh_body.extend_from_slice(&t.none);
    let mut inh = ow_package::testkit::Export::new(weapon_type, "InheritedSkippedPhysicsDef", inh_body);
    inh.archetype = skipped_arch;
    t.p.add_export_with(inh);
    // Clean override child whose archetype skipped `PhysicsAsset`, overriding `PhysicsAsset` cleanly to None (0i32).
    let mut clean_body = ints(&[0]);
    clean_body.extend(t.p.object_tag("PhysicsAsset", 0));
    clean_body.extend_from_slice(&t.none);
    let mut clean = ow_package::testkit::Export::new(weapon_type, "CleanOverridePhysicsDef", clean_body);
    clean.archetype = skipped_arch;
    t.p.add_export_with(clean);
    // `WillowItem` export whose `DefinitionData` tag has the wrong kind (skipped during decode).
    let mut skipped_item_body = ints(&[0]);
    skipped_item_body.extend(t.p.int_tag("DefinitionData", 9));
    skipped_item_body.extend_from_slice(&t.none);
    t.p.add_export(item, "SkippedDefDataItem", skipped_item_body);
    let pickup = t.class("WillowPickup", actor);
    for b in ["bUseRBPhysics", "bForceRBToSleep", "bTorque", "bTorqueTemporary"] {
        t.prop("Bool", pickup, b, 0, 0);
    }
    t.prop("Float", pickup, "MaxRBAwakeTime", 0, 0);
    t.prop("Struct", pickup, "RotationRate", 0, rotator);
    t.prop("Struct", pickup, "Torque", 0, vector);
    t.prop("Object", pickup, "Inventory", 0, inventory);
    t.prop("Int", pickup, "MaxImpactEffectPlayCount", 0, 0);
    t.prop("Float", pickup, "ImpactEffectDelay", 0, 0);
    t.prop("Object", pickup, "ImpactVelocityAkRtpc", 0, object);
    // A pickup whose MaxRBAwakeTime is a plain FloatAttribute, shadowing the parent's float (#625 r2, item 1).
    let attr_pickup = t.class("ToyAttrAwakePickup", pickup);
    t.prop("FloatAttribute", attr_pickup, "MaxRBAwakeTime", ow_object::layout::PropertyDecl::PLAIN_ATTRIBUTE, 0);
    let spec = FunctionSpec::new(NATIVE, "InitializePickupForRBPhysics");
    t.function(pickup, "InitializePickupForRBPhysics", &[], None, &[], &spec, |_| None);
    let globals = t.class("WillowGlobals", object);
    t.prop("Object", globals, "TheGlobalsDefinition", 0, gbx_definition);
    let gd = t.class("GlobalsDefinition", gbx_definition);
    for f in ["DropImpactEffectMax", "DropImpactEffectDelay", "DropImpactEffectThreshold"] {
        t.prop("Float", gd, f, 0, 0);
    }
    t.prop("Object", gd, "DropImpactEffectVelocityAkRtpc", 0, object);
    // The spin range, only on this subclass: the plain definition lacks it (review r1 of #587, item 3).
    let spin = t.class("ToySpinGlobalsDefinition", gd);
    for f in SPIN_FIELDS {
        t.prop("Float", spin, f, 0, 0);
    }
    // A globals definition whose `DropImpactEffectDelay` is declared an int, shadowing the parent's float (#625 r1,
    // item 2).
    let bad = t.class("ToyBadImpactGlobalsDefinition", gd);
    t.prop("Int", bad, "DropImpactEffectDelay", 0, 0);
    t.build()
}

/// A world with the pickup (`bUseRBPhysics` set, `MaxRBAwakeTime` 15), a skeletal mesh as its `CollisionComponent`
/// (owned by the pickup, `CollideActors` clear), a weapon whose definition holds a physics asset, the globals and
/// their definition (invented impact and spin values), the timers and the world query.
struct Fx {
    vm: Vm,
    dir: PathBuf,
    pickup: ObjRef,
    mesh: ObjRef,
    weapon: ObjRef,
    definition: ObjRef,
    asset: ObjRef,
    unloaded: ObjRef,
    rtpc: ObjRef,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx_mode(mode: ParityMode) -> Fx {
    fx_with(mode, GD_SPIN, true)
}

const GD_SPIN: &str = "WillowGame.ToySpinGlobalsDefinition";
const GD_PLAIN: &str = "WillowGame.GlobalsDefinition";
const GD_BAD_IMPACT: &str = "WillowGame.ToyBadImpactGlobalsDefinition";

/// The world, its globals definition of class `gd`; with `warm` false that class's code is never loaded (its layout is
/// defined by the store, and the object made from the default without `Vm::find_class`).
fn fx_with(mode: ParityMode, gd_class: &str, warm: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-pickup-rb-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, g, w) = (engine(), gearbox(), willow_game());
    let files = [("Engine.upk", e.as_slice()), ("GearboxFramework.upk", g.as_slice()), ("WillowGame.upk", w.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all());
    for c in ["Engine.ToyMesh", "Engine.ActorComponent", "WillowGame.WillowPickup"] {
        vm.find_class(c).unwrap();
    }
    if warm {
        vm.find_class(gd_class).unwrap();
    }
    register(&mut vm).unwrap();
    vm.add_service(ow_world::timers::Timers::new()).unwrap();
    let holder = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ToyHolderObject").unwrap()).unwrap().unwrap();
    let Value::Object(Some(unloaded)) = get(&vm, holder, "Target") else { panic!("the holder's target") };
    assert!(vm.defs.is_unloaded(&vm.space, unloaded), "an unloaded definition handle");
    let pickup = make(&mut vm, "WillowGame.WillowPickup");
    set(&mut vm, pickup, "bUseRBPhysics", Value::Bool(true));
    set(&mut vm, pickup, "MaxRBAwakeTime", Value::Float(15.0));
    let mesh = make(&mut vm, "Engine.ToyMesh");
    set(&mut vm, mesh, "Owner", Value::Object(Some(pickup)));
    set(&mut vm, pickup, "CollisionComponent", Value::Object(Some(mesh)));
    let asset = make(&mut vm, "Engine.PhysicsAsset");
    let definition = make(&mut vm, "WillowGame.WeaponTypeDefinition");
    set(&mut vm, definition, "PhysicsAsset", Value::Object(Some(asset)));
    let weapon = make(&mut vm, "WillowGame.WillowWeapon");
    set(&mut vm, pickup, "Inventory", Value::Object(Some(weapon)));
    let globals = make(&mut vm, "WillowGame.WillowGlobals");
    let gd = if warm {
        make(&mut vm, gd_class)
    } else {
        let c = vm.defs.class_id(&mut vm.space, gd_class).unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut vm, c).unwrap()
    };
    set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(Some(gd)));
    let rtpc = make(&mut vm, "Engine.Object");
    for (f, v) in [
        ("DropImpactEffectMax", 3.7),
        ("DropImpactEffectDelay", 0.5),
        ("DropImpactEffectThreshold", 41.0),
    ] {
        if gd_class == GD_BAD_IMPACT && f == "DropImpactEffectDelay" {
            continue;
        }
        set(&mut vm, gd, f, Value::Float(v));
    }
    if gd_class == GD_SPIN {
        for (f, v) in SPIN_FIELDS.into_iter().zip([1.0, 2.0, 3.0, 4.0]) {
            set(&mut vm, gd, f, Value::Float(v));
        }
    }
    set(&mut vm, gd, "DropImpactEffectVelocityAkRtpc", Value::Object(Some(rtpc)));
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(globals);
    let mut x = Fx { vm, dir, pickup, mesh, weapon, definition, asset, unloaded, rtpc };
    x.set_definition(Some(definition));
    x
}

fn make(vm: &mut Vm, class: &str) -> ObjRef {
    let c = vm.find_class(class).unwrap();
    ow_vm::interp::instantiate_from_defaults(vm, c).unwrap()
}

fn set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

/// Field `name` of struct value `v`, by the struct's layout.
fn field(vm: &Vm, v: &Value, name: &str) -> Value {
    let Value::Struct(s) = v else { panic!("{name}: not a struct") };
    let layout = vm.space.classes.struct_layout(s.ty).unwrap();
    let (i, _) = layout.field(vm.space.names.find(name).unwrap()).unwrap();
    s.fields[i as usize].clone()
}

/// `v`, a struct, with every field `value`.
fn filled(v: &Value, value: Value) -> Value {
    let Value::Struct(s) = v else { panic!("not a struct") };
    Value::Struct(Rc::new(StructValue { ty: s.ty, fields: vec![value; s.fields.len()] }))
}

fn fx() -> Fx {
    fx_mode(ParityMode::Off)
}

impl Fx {
    fn obj(&mut self, class: &str) -> ObjRef {
        make(&mut self.vm, class)
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        set(&mut self.vm, o, name, v);
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        get(&self.vm, o, name)
    }

    fn set_definition(&mut self, d: Option<ObjRef>) {
        let data = filled(&self.get(self.weapon, "DefinitionData"), Value::Object(d));
        let w = self.weapon;
        self.set(w, "DefinitionData", data);
    }

    fn call(&mut self) -> Result<Value, VmError> {
        let f = self.vm.find_function(RB_FN)?;
        let p = self.pickup;
        Ok(self.vm.call(f, Some(p), vec![])?.ret)
    }

    /// Every value of the pickup and the mesh, and the pickup's timers: what a refusal must leave unchanged.
    fn state(&self) -> (Vec<Value>, Vec<Value>, usize, [u64; 3]) {
        let all = |o: ObjRef| -> Vec<Value> { self.vm.space.heap.get(o).unwrap().slots.to_vec() };
        let timers = ow_world::timers::timers_of(&self.vm).unwrap().borrow().of(self.pickup).len();
        let counters = [self.vm.space.heap.committed_writes(), self.vm.rng.draws(), (self.vm.defs.load_transitions() + self.vm.class_code_loads())];
        (all(self.pickup), all(self.mesh), timers, counters)
    }

    fn timer(&self, func: &str) -> Option<(f32, bool)> {
        let name = self.vm.space.names.find(func)?;
        let timers = ow_world::timers::timers_of(&self.vm).unwrap();
        let t = timers.borrow();
        t.of(self.pickup).iter().find(|t| t.func == name).map(|t| (t.rate, t.looping))
    }

    fn bits(&self) -> Vec<(&'static str, bool)> {
        let v = self.get(self.mesh, "RBCollideWithChannels");
        BITS.iter()
            .map(|&b| match field(&self.vm, &v, b) {
                Value::Bool(x) => (b, x),
                other => panic!("{b}: {other:?}"),
            })
            .collect()
    }

    fn vector(&self, o: ObjRef, name: &str) -> [f32; 3] {
        let v = self.get(o, name);
        ["X", "Y", "Z"].map(|f| match field(&self.vm, &v, f) {
            Value::Float(x) => x,
            other => panic!("{f}: {other:?}"),
        })
    }
}

fn refused(x: &mut Fx, missing: Missing, what: &str, record: &str) {
    let before = x.state();
    let n = match x.call() {
        Err(VmError::NotYet(n)) => n,
        other => panic!("{what}: expected NotYet, got {other:?}"),
    };
    assert_eq!((n.missing, n.what.as_ref(), n.record), (missing, what, record));
    assert!(!ow_core::notyet::is_partial_writes(&n.what), "a preflight refusal is unmarked");
    assert_eq!(x.state(), before, "{what}: nothing written, no timer, and #518's three counters unchanged");
}

/// `bUseRBPhysics` clear: nothing at all, not even the declarations past it.
#[test]
fn a_pickup_that_skips_the_rigid_body_set_up_is_left_alone() {
    let mut x = fx();
    x.set(x.pickup, "bUseRBPhysics", Value::Bool(false));
    let before = x.state();
    assert_eq!(x.call().unwrap(), Value::None);
    assert_eq!(x.state(), before);
}

/// Without a `PrimitiveComponent`: steps 1, 2, 5 and 7 only, and no globals asked for (the world's query is not
/// consulted: the pickup world here has none).
#[test]
fn without_a_primitive_component_only_the_pickups_own_steps_run() {
    for none in [true, false] {
        let mut x = fx();
        let mesh_before = x.state().1;
        if none {
            x.set(x.pickup, "CollisionComponent", Value::Object(None));
        } else {
            let plain = x.obj("Engine.ActorComponent");
            x.set(x.pickup, "CollisionComponent", Value::Object(Some(plain)));
        }
        // Globals without a definition: consulting them would refuse.
        let bare = x.obj("WillowGame.WillowGlobals");
        x.vm.service::<ow_world::query::WorldQuery>().unwrap().borrow_mut().set_globals(bare);
        x.set(x.pickup, "bForceRBToSleep", Value::Bool(true));
        let rate = filled(&x.get(x.pickup, "RotationRate"), Value::Int(5));
        x.set(x.pickup, "RotationRate", rate);
        let draws = x.vm.rng.draws();
        assert_eq!(x.call().unwrap(), Value::None, "none: {none}");
        assert_eq!(x.get(x.pickup, "bForceRBToSleep"), Value::Bool(false));
        let rate = x.get(x.pickup, "RotationRate");
        assert_eq!(rate, filled(&rate, Value::Int(0)), "RotationRate zero");
        assert_eq!(x.get(x.pickup, "Physics"), Value::Byte(1), "PHYS_RigidBody by name");
        assert_eq!(x.timer("MaxRBAwakeTimer"), Some((15.0, false)));
        assert_eq!(x.timer("CheckForRigidBodySleepState"), Some((1.0, true)));
        assert_eq!(x.timer("EnableRagdollCollision"), Some((0.3, false)));
        assert_eq!(x.vm.rng.draws(), draws, "no spin without a component");
        assert_eq!(x.state().1, mesh_before, "the mesh is not touched");
        assert_eq!(x.get(x.pickup, "MaxImpactEffectPlayCount"), Value::Int(0), "no impact fields without a component");
    }
}

/// The slice's case: a skeletal mesh owned by the pickup, `CollideActors` clear, a definition with a physics asset.
/// Every step 4 write lands, the asset branch at rest is logged, and the spin draws three times on the engine-seeded
/// stand-in only.
#[test]
fn the_asset_branch_runs_at_rest_with_every_write() {
    let mut x = fx();
    // The seven bits the native sets start clear; the two it clears and the unrelated `Pawn` start set.
    let start = filled(&x.get(x.mesh, "RBCollideWithChannels"), Value::Bool(false));
    let start = with_fields(&x.vm, &start, &[("Pawn", Value::Bool(true)), ("WillowPickup", Value::Bool(true)), ("DeadPawn", Value::Bool(true))], "test").unwrap();
    x.set(x.mesh, "RBCollideWithChannels", start);
    let draws = x.vm.rng.draws();
    assert_eq!(x.call().unwrap(), Value::None);
    assert_eq!(x.vector(x.mesh, "Scale3D"), [1.0; 3]);
    for (f, v) in [
        ("BlockRigidBody", true),
        ("CollideActors", true),
        ("bNeedsReattach", true),
        ("BlockActors", false),
        ("bHasPhysicsAssetInstance", true),
        ("bNotifyRigidBodyCollision", true),
    ] {
        assert_eq!(x.get(x.mesh, f), Value::Bool(v), "{f}");
    }
    assert_eq!(x.get(x.mesh, "PhysicsWeight"), Value::Float(1.0));
    assert_eq!(x.get(x.mesh, "PhysicsAsset"), Value::Object(Some(x.asset)));
    assert_eq!(x.get(x.pickup, "MaxImpactEffectPlayCount"), Value::Int(3), "3.7 truncated");
    assert_eq!(x.get(x.pickup, "ImpactEffectDelay"), Value::Float(0.5));
    assert_eq!(x.get(x.pickup, "ImpactVelocityAkRtpc"), Value::Object(Some(x.rtpc)));
    assert_eq!(x.get(x.mesh, "ScriptRigidBodyCollisionThresholdCompiled"), Value::Byte(10), "41 x 0.25 truncated");
    assert_eq!(x.get(x.mesh, "RBChannel"), Value::Byte(2), "RBCC_WillowPickup by name");
    let want: Vec<(&str, bool)> = BITS.iter().map(|&b| (b, !matches!(b, "WillowPickup" | "DeadPawn"))).collect();
    assert_eq!(x.bits(), want, "two cleared, seven set, Pawn kept");
    assert_eq!(x.get(x.pickup, "Physics"), Value::Byte(1));
    assert_eq!(x.timer("EnableRagdollCollision"), Some((0.3, false)));
    assert_eq!(x.vm.rng.draws() - draws, 3, "the spin's three draws");
    assert_eq!(x.vm.rng.engine_seeded().draws(), 3, "all three on the engine-seeded stand-in, so no other stream moved");
    assert!(x.vm.log.iter().any(|l| l.contains("answered at rest") && l.contains("UNVERIFIED")), "{:?}", x.vm.log);
}

/// `CollideActors` already set: no reattach. `bTorque` set: no draw, and `bTorqueTemporary` clears it.
#[test]
fn the_torque_path_makes_no_draw_and_a_set_collide_flag_no_reattach() {
    let mut x = fx();
    x.set(x.mesh, "CollideActors", Value::Bool(true));
    x.set(x.pickup, "bTorque", Value::Bool(true));
    x.set(x.pickup, "bTorqueTemporary", Value::Bool(true));
    let draws = x.vm.rng.draws();
    x.call().unwrap();
    assert_eq!(x.get(x.mesh, "bNeedsReattach"), Value::Bool(false), "no reattach");
    assert_eq!(x.get(x.pickup, "bTorque"), Value::Bool(false), "the temporary torque is cleared");
    assert_eq!(x.vm.rng.draws(), draws, "no draw");
    // A torque kept: bTorque stays.
    let mut x = fx();
    x.set(x.pickup, "bTorque", Value::Bool(true));
    x.call().unwrap();
    assert_eq!(x.get(x.pickup, "bTorque"), Value::Bool(true));
}

/// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §4.2 & decision `2026-12-04-32` R3:
/// - Default (without `AtRestBodyPose`): missing inventory, definition, or `PhysicsAsset` refuses
///   `LayerAbsent(PHYSICS_LAYER)` (`NO_ASSET`) with zero writes.
/// - With `AtRestBodyPose` enabled OUTSIDE R3 scope (`WillowWeapon` or `Inventory == None`): still refuses
///   `LayerAbsent(PHYSICS_LAYER)` (`NO_ASSET`) with zero writes.
/// - Strictly INSIDE R3 scope (`AtRestBodyPose` enabled + `WillowItem` without `PhysicsAsset`): logs
///   `AT_REST_NO_ASSET`, skips skeletal asset writes, and runs the remaining rigid-body writes.
#[test]
fn the_branch_without_a_physics_asset_enforces_r3_scope() {
    // 1. Default (without AtRestBodyPose): all three cases refuse LayerAbsent(PHYSICS_LAYER), zero writes.
    for case in ["no_inventory", "no_definition", "no_asset"] {
        let mut x = fx();
        match case {
            "no_inventory" => x.set(x.pickup, "Inventory", Value::Object(None)),
            "no_definition" => x.set_definition(None),
            "no_asset" => {
                let d = x.definition;
                x.set(d, "PhysicsAsset", Value::Object(None));
            }
            _ => unreachable!(),
        }
        refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);
    }

    // 2. Link 6's `AtRestBodyPose` alone (WITHOUT `L5PickupAtRestRbNoOp`) STILL refuses LayerAbsent even for a
    //    `WillowItem`, AND `L5PickupAtRestRbNoOp` outside R3 (`WillowWeapon` or `Inventory == None`) still refuses!
    {
        let mut x = fx();
        crate::pickup_take::enable_at_rest_body_pose(&mut x.vm).unwrap();
        let item = x.obj("WillowGame.WillowItem");
        x.set(x.pickup, "Inventory", Value::Object(Some(item)));
        refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);
    }
    for case in ["weapon_no_asset", "no_inventory"] {
        let mut x = fx();
        enable_l5_pickup_at_rest_rb_no_op(&mut x.vm).unwrap();
        match case {
            "weapon_no_asset" => {
                let d = x.definition;
                x.set(d, "PhysicsAsset", Value::Object(None));
            }
            "no_inventory" => x.set(x.pickup, "Inventory", Value::Object(None)),
            _ => unreachable!(),
        }
        refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);
    }

    // 3. Strictly INSIDE R3 L5 scope (`L5PickupAtRestRbNoOp` + `WillowItem` without `PhysicsAsset`): runs at-rest no-op!
    let mut x = fx();
    enable_l5_pickup_at_rest_rb_no_op(&mut x.vm).unwrap();
    let item = x.obj("WillowGame.WillowItem");
    x.set(x.pickup, "Inventory", Value::Object(Some(item)));
    let draws = x.vm.rng.draws();
    assert_eq!(x.call().unwrap(), Value::None);
    assert_eq!(x.get(x.mesh, "PhysicsWeight"), Value::Float(0.0), "no asset write");
    assert_eq!(x.get(x.mesh, "PhysicsAsset"), Value::Object(None), "no asset write");
    assert_eq!(x.get(x.mesh, "bHasPhysicsAssetInstance"), Value::Bool(false), "no asset write");
    assert_eq!(x.get(x.mesh, "BlockRigidBody"), Value::Bool(true));
    assert_eq!(x.get(x.mesh, "CollideActors"), Value::Bool(true));
    assert_eq!(x.get(x.mesh, "bNotifyRigidBodyCollision"), Value::Bool(true));
    assert_eq!(x.get(x.pickup, "MaxImpactEffectPlayCount"), Value::Int(3));
    assert_eq!(x.get(x.pickup, "Physics"), Value::Byte(1));
    assert_eq!(x.timer("EnableRagdollCollision"), Some((0.3, false)));
    assert_eq!(x.vm.rng.draws() - draws, 3, "spin still draws");
    assert!(x.vm.log.iter().any(|l| l.contains(AT_REST_NO_ASSET)), "{:?}", x.vm.log);
}

/// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §4.2 & R3: a non-skeletal `PrimitiveComponent` refuses
/// `LayerAbsent(PHYSICS_LAYER)` by default and for `WillowWeapon`, and runs `InitializeRBPhysics` at rest strictly for
/// a `WillowItem` pickup with `AtRestBodyPose` enabled.
#[test]
fn a_primitive_that_is_not_a_skeletal_mesh_enforces_r3_scope() {
    // Default (no AtRestBodyPose) -> LayerAbsent(PHYSICS_LAYER).
    let mut x = fx();
    let primitive = x.obj("Engine.PrimitiveComponent");
    x.set(primitive, "CollideActors", Value::Bool(true));
    x.set(x.pickup, "CollisionComponent", Value::Object(Some(primitive)));
    x.mesh = primitive;
    refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);

    // Link 6 AtRestBodyPose alone + WillowItem -> still refuses LayerAbsent(PHYSICS_LAYER) (outside L5 scope).
    crate::pickup_take::enable_at_rest_body_pose(&mut x.vm).unwrap();
    let item = x.obj("WillowGame.WillowItem");
    x.set(x.pickup, "Inventory", Value::Object(Some(item)));
    refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);

    // L5PickupAtRestRbNoOp + WillowWeapon -> still refuses LayerAbsent(PHYSICS_LAYER).
    enable_l5_pickup_at_rest_rb_no_op(&mut x.vm).unwrap();
    let weapon = x.obj("WillowGame.WillowWeapon");
    x.set(x.pickup, "Inventory", Value::Object(Some(weapon)));
    refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);

    // L5PickupAtRestRbNoOp + WillowItem (inside L5 R3 scope) -> AT_REST_NO_ASSET!
    x.set(x.pickup, "Inventory", Value::Object(Some(item)));
    assert_eq!(x.call().unwrap(), Value::None);
    assert_eq!(x.get(primitive, "BlockRigidBody"), Value::Bool(true));
    assert_eq!(x.get(primitive, "bNotifyRigidBodyCollision"), Value::Bool(true));
    assert_eq!(x.get(x.pickup, "MaxImpactEffectPlayCount"), Value::Int(3));
    assert_eq!(x.get(x.pickup, "Physics"), Value::Byte(1));
    assert_eq!(x.timer("EnableRagdollCollision"), Some((0.3, false)));
    assert!(x.vm.log.iter().any(|l| l.contains(AT_REST_NO_ASSET)), "{:?}", x.vm.log);
}

/// Refusal 5: a definition handle the store has not loaded, refused as `LayerAbsent(DEFS_LAYER)` without loading it.
#[test]
fn an_unloaded_definition_is_not_read_and_not_loaded() {
    let mut x = fx();
    let u = x.unloaded;
    x.set_definition(Some(u));
    let loads = x.vm.defs.load_transitions() + x.vm.class_code_loads();
    refused(&mut x, Missing::LayerAbsent(DEFS_LAYER), UNLOADED_DEFINITION, RECORD_RB);
    assert!(x.vm.defs.is_unloaded(&x.vm.space, u) && (x.vm.defs.load_transitions() + x.vm.class_code_loads()) == loads, "not loaded");
}

/// Refusals 3 and 4 (the deferred reattach, `CollideActors` clear), and the owner cases that get the flag only.
#[test]
fn the_reattach_refuses_a_static_or_tick_disabled_owner_and_an_ownerless_scene() {
    for flag in ["bStatic", "bTickIsDisabled"] {
        let mut x = fx();
        let owner = x.obj("Engine.Actor");
        x.set(owner, flag, Value::Bool(true));
        x.set(x.mesh, "Owner", Value::Object(Some(owner)));
        refused(&mut x, Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_OWNER, RECORD);
        // The same owner being destroyed: the flag only.
        x.set(owner, "bDeleteMe", Value::Bool(true));
        x.call().unwrap();
        assert_eq!(x.get(x.mesh, "bNeedsReattach"), Value::Bool(true), "{flag} with bDeleteMe");
    }
    let mut x = fx();
    x.set(x.mesh, "Owner", Value::Object(None));
    let scene = filled(&x.get(x.mesh, "Scene"), Value::Int(1));
    x.set(x.mesh, "Scene", scene);
    refused(&mut x, Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_SCENE, RECORD);
    // No owner and an empty scene: the flag only.
    let scene = filled(&x.get(x.mesh, "Scene"), Value::Int(0));
    x.set(x.mesh, "Scene", scene);
    x.call().unwrap();
    assert_eq!(x.get(x.mesh, "bNeedsReattach"), Value::Bool(true));
}

/// The globals definition missing from the world (its preflight's own refusal) comes before any write.
#[test]
fn the_globals_refusal_comes_before_any_write() {
    let mut x = fx();
    let globals = x.obj("WillowGame.WillowGlobals");
    x.vm.service::<ow_world::query::WorldQuery>().unwrap().borrow_mut().set_globals(globals);
    let before = x.state();
    match x.call() {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(!ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(x.state(), before);
}

/// Reference binds nothing (the stub policy refuses the call).
#[test]
fn reference_binds_nothing() {
    let x = fx_mode(ParityMode::Reference);
    assert!(!x.vm.has_native(INIT_RB_PHYSICS));
}

/// Review r1 of #587, item 1: a globals definition whose class layout is defined but whose code was never loaded is
/// refused before any write, and the preflight loads and registers nothing (the class stays cold).
#[test]
fn a_cold_globals_definition_class_is_refused_and_stays_cold() {
    let mut x = fx_with(ParityMode::Off, GD_SPIN, false);
    let class = x.vm.space.classes.by_path(GD_PLAIN).unwrap();
    assert!(!x.vm.class_code_loaded(class), "the fixture's class is cold");
    let before = x.state();
    match x.call() {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(n.what.contains("not loaded (a class load is a write)"), "{n}");
            assert!(!ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(x.state(), before);
    assert!(!x.vm.class_code_loaded(class), "nothing registered");
}

/// Review r2 of #587 (low 1): with both globals classes cold, the declared `GearboxGlobalsDefinition` is refused first,
/// and neither class gets its code registered. Code registration moves none of #518's counters, so the test reads
/// `Vm::class_code_loaded` for both classes, not only `state()`.
#[test]
fn both_cold_globals_classes_stay_cold() {
    let mut x = fx_with(ParityMode::Off, GD_SPIN, false);
    let classes = ["GearboxFramework.GearboxGlobalsDefinition", GD_PLAIN].map(|p| x.vm.space.classes.by_path(p).unwrap());
    let cold = |x: &Fx| classes.map(|c| !x.vm.class_code_loaded(c));
    assert_eq!(cold(&x), [true, true], "both classes start cold");
    let before = x.state();
    match x.call() {
        Err(VmError::NotYet(n)) => {
            assert!(n.what.contains("GearboxFramework.GearboxGlobalsDefinition, not loaded"), "{n}");
            assert!(!ow_core::notyet::is_partial_writes(&n.what), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(x.state(), before);
    assert_eq!(cold(&x), [true, true], "neither class's code registered");
}

/// Review r1 of #587, item 2: a timer service already borrowed refuses before the first write.
#[test]
fn a_borrowed_timer_service_refuses_before_any_write() {
    let mut x = fx();
    let before = x.state();
    let timers = ow_world::timers::timers_of(&x.vm).unwrap();
    let held = timers.borrow_mut();
    let e = x.call().unwrap_err();
    drop(held);
    assert!(matches!(e, VmError::ServiceBorrowed(_)), "{e:?}");
    assert_eq!(x.state(), before, "bForceRBToSleep and every other field unchanged");
}

/// Review r1 of #587, item 2: a mesh missing its `bHasPhysicsAssetInstance` slot fails in the preflight, so the timers
/// and the earlier fields are not changed.
#[test]
fn a_missing_destination_slot_refuses_before_any_write() {
    let mut x = fx();
    let class = x.vm.space.heap.get(x.mesh).unwrap().class;
    let p = x.vm.space.prop(class, "bHasPhysicsAssetInstance").unwrap();
    let slot = x.vm.space.classes.resolve(class, PropAddr::scalar(p)).unwrap();
    let before_slots = x.vm.space.heap.get(x.mesh).unwrap().slots.len();
    assert!(slot < before_slots);
    // Every field the native reads on the mesh before it plans the asset writes sits in the kept slots.
    x.vm.space.heap.get_mut(x.mesh).unwrap().slots.truncate(slot);
    let before = x.state();
    let e = x.call().unwrap_err();
    assert!(!matches!(e, VmError::NotYet(_)), "a data error, not a NotYet: {e:?}");
    assert_eq!(x.state(), before, "no timer and no field written");
}

/// Review r1 of #587, item 3: each field is checked only on the branch that uses it. A torque call passes with a
/// globals definition that has no spin range; a mesh with `CollideActors` set passes without the reattach fields.
#[test]
fn fields_are_checked_only_on_the_branch_that_uses_them() {
    let mut x = fx_with(ParityMode::Off, GD_PLAIN, true);
    x.set(x.pickup, "bTorque", Value::Bool(true));
    x.call().expect("the torque path reads no spin range");
    let mut x = fx_with(ParityMode::Off, GD_PLAIN, true);
    let e = x.call().unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("PickupSpin")), "the spin path needs it: {e:?}");
    let mut x = fx();
    let bare = x.obj("Engine.SkeletalMeshComponent");
    x.set(bare, "CollideActors", Value::Bool(true));
    x.set(x.pickup, "CollisionComponent", Value::Object(Some(bare)));
    x.mesh = bare;
    x.call().expect("no reattach, so no reattach fields");
    assert_eq!(x.get(bare, "bHasPhysicsAssetInstance"), Value::Bool(true));
}

/// A call refused as a data error: its message, with nothing written, no timer, and #518's three counters unchanged.
fn refused_script(x: &mut Fx) -> String {
    let before = x.state();
    let message = match x.call() {
        Err(VmError::Script { message, .. }) => message,
        other => panic!("expected a data error, got {other:?}"),
    };
    assert_eq!(x.state(), before, "nothing written: {message}");
    message
}

/// #625 r1, item 2 (the hub's ruling): a malformed declaration on the chosen path is a data error before any write,
/// even where a valid refusal would follow it; one on a path not taken is never read.
#[test]
fn a_malformed_declaration_on_the_chosen_path_refuses_before_any_write() {
    // The asset path copies G's DropImpactEffectDelay: declared an int, refused before the first write.
    let mut x = fx_with(ParityMode::Off, GD_BAD_IMPACT, true);
    x.set(x.pickup, "bTorque", Value::Bool(true));
    let message = refused_script(&mut x);
    assert!(message.contains("DropImpactEffectDelay"), "{message}");
    // A primitive with a malformed BlockActors, which the path reads before refusal 2: the data error comes first.
    let mut x = fx();
    let primitive = x.obj("Engine.ToyBadPrimitive");
    x.set(primitive, "CollideActors", Value::Bool(true));
    x.set(x.pickup, "CollisionComponent", Value::Object(Some(primitive)));
    x.mesh = primitive;
    let message = refused_script(&mut x);
    assert!(message.contains("BlockActors"), "{message}");
    // A non-skeletal primitive outside R3 refuses NO_ASSET before reading G's impact fields; inside R3
    // (AtRestBodyPose + WillowItem), it copies G's impact fields so G's malformed declaration refuses write-free.
    let mut x = fx_with(ParityMode::Off, GD_BAD_IMPACT, true);
    let primitive = x.obj("Engine.PrimitiveComponent");
    x.set(primitive, "CollideActors", Value::Bool(true));
    x.set(x.pickup, "CollisionComponent", Value::Object(Some(primitive)));
    x.mesh = primitive;
    refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);
    enable_l5_pickup_at_rest_rb_no_op(&mut x.vm).unwrap();
    let item = x.obj("WillowGame.WillowItem");
    x.set(x.pickup, "Inventory", Value::Object(Some(item)));
    let message = refused_script(&mut x);
    assert!(message.contains("DropImpactEffectDelay"), "{message}");
}

/// #625 r2, item 1: `MaxRBAwakeTime` and the asset path's `PhysicsWeight` must be declared exact floats. A plain
/// `FloatAttribute` also holds a float value, so only the declaration check refuses it, before any write.
#[test]
fn a_float_attribute_declaration_is_not_a_float() {
    // The pickup's awake time, on the path with no primitive.
    let mut x = fx();
    let other = x.obj("WillowGame.ToyAttrAwakePickup");
    x.set(other, "bUseRBPhysics", Value::Bool(true));
    x.pickup = other;
    let message = refused_script(&mut x);
    assert!(message.contains("MaxRBAwakeTime"), "{message}");
    // The asset path's PhysicsWeight.
    let mut x = fx();
    let mesh = x.obj("Engine.ToyAttrWeightMesh");
    let pickup = x.pickup;
    x.set(mesh, "Owner", Value::Object(Some(pickup)));
    x.set(x.pickup, "CollisionComponent", Value::Object(Some(mesh)));
    x.mesh = mesh;
    let message = refused_script(&mut x);
    assert!(message.contains("PhysicsWeight"), "{message}");
}

/// #625 r2, item 2: an owned mesh with `CollideActors` clear and an owner that needs no update runs the reattach
/// without a `Scene` declaration, which only the ownerless path reads.
#[test]
fn the_owned_reattach_reads_no_scene() {
    let mut x = fx();
    let owned = x.obj("Engine.ToyOwnedMesh");
    let pickup = x.pickup;
    x.set(owned, "Owner", Value::Object(Some(pickup)));
    x.set(x.pickup, "CollisionComponent", Value::Object(Some(owned)));
    x.mesh = owned;
    x.call().expect("the owned path reads no Scene");
    assert_eq!(x.get(owned, "bNeedsReattach"), Value::Bool(true));
    assert_eq!(x.get(owned, "CollideActors"), Value::Bool(true));
}

/// Pre-Sol fix: when `InventoryDefinition.PhysicsAsset` was skipped directly OR inherited from a skipped archetype
/// (`DefStore::is_skipped_or_inherited`), `InitializePickupForRBPhysics` refuses write-free as `NotRead` instead of
/// silently falling back to `None`.
#[test]
fn skipped_physics_asset_refuses_not_read_before_any_write() {
    for path in ["WillowGame.SkippedPhysicsDef", "WillowGame.InheritedSkippedPhysicsDef"] {
        let mut x = fx();
        let skipped = x
            .vm
            .defs
            .find(&mut x.vm.space, &ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap();
        let cls = x.vm.space.heap.get(skipped).unwrap().class;
        let prop = x.vm.space.prop(cls, "PhysicsAsset").unwrap();
        assert!(
            x.vm.defs.is_skipped_or_inherited(&x.vm.space, skipped, prop),
            "{path}: store marked PhysicsAsset skipped or inherited"
        );
        x.set_definition(Some(skipped));
        let before = x.state();
        match x.call() {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{path}: {n}");
                assert!(n.what.contains("PhysicsAsset"), "{path}: {n}");
            }
            other => panic!("{path}: expected NotRead for skipped PhysicsAsset, got {other:?}"),
        }
        assert_eq!(x.state(), before, "{path}: nothing written");
    }
}

/// Sol r1 Finding 5:
/// 1. Skipped `Inventory.DefinitionData` refuses write-free as `NotRead` even when `L5PickupAtRestRbNoOp` is enabled,
///    preventing a skipped definition reference from silently selecting the at-rest no-op path.
/// 2. A child export that cleanly overrides `PhysicsAsset` from a skipped archetype (`CleanOverridePhysicsDef`) is NOT
///    falsely rejected by `check_not_skipped` (no manual `e.archetype` walk overriding `is_skipped_or_inherited`).
#[test]
fn sol_r1_skipped_definition_data_refuses_and_clean_override_passes() {
    // 1. Skipped `WillowItem.DefinitionData` refuses `NotRead` write-free even with L5 R3 enabled.
    let mut x = fx();
    enable_l5_pickup_at_rest_rb_no_op(&mut x.vm).unwrap();
    let skipped_item = x
        .vm
        .defs
        .find(&mut x.vm.space, &ObjectPath::parse("WillowGame.SkippedDefDataItem").unwrap())
        .unwrap()
        .unwrap();
    x.set(x.pickup, "Inventory", Value::Object(Some(skipped_item)));
    let before = x.state();
    match x.call() {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(n.what.contains("DefinitionData"), "{n}");
        }
        other => panic!("expected NotRead for skipped DefinitionData, got {other:?}"),
    }
    assert_eq!(x.state(), before, "nothing written");

    // 2. Clean override on `CleanOverridePhysicsDef` (whose archetype `SkippedPhysicsDef` skipped `PhysicsAsset`)
    //    must NOT be rejected as skipped -> reaches `NO_ASSET` (`LayerAbsent(PHYSICS_LAYER)`) instead of `NotRead`!
    let mut x = fx();
    let clean = x
        .vm
        .defs
        .find(&mut x.vm.space, &ObjectPath::parse("WillowGame.CleanOverridePhysicsDef").unwrap())
        .unwrap()
        .unwrap();
    // Also simulate a runtime `archetype` link back to the skipped archetype to ensure `check_not_skipped` relies
    // solely on `is_skipped_or_inherited` and never walks `e.archetype` over a clean override.
    let arch = x
        .vm
        .defs
        .find(&mut x.vm.space, &ObjectPath::parse("WillowGame.SkippedPhysicsDef").unwrap())
        .unwrap()
        .unwrap();
    x.vm.space.heap.get_mut(clean).unwrap().archetype = Some(arch);
    x.set_definition(Some(clean));
    refused(&mut x, Missing::LayerAbsent(PHYSICS_LAYER), NO_ASSET, RECORD_RB);
}
