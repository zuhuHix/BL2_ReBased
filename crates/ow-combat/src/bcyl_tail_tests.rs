//! NATIVE_BOUNDING_CYLINDER_AND_AFTER.md section 9, tests 2 to 9, on invented classes (AGENTS.md rule 9: the class
//! and field names are the packages'; every value is invented). AI-assisted (Claude Code).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{FunctionDecl, NativePack, Vm, audit_new_vms};
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    reference: StructId,
    shake: StructId,
    gore_trigger: StructId,
    ak_playing: StructId,
    array_mirror: StructId,
    sparse_mirror: StructId,
    set_mirror: StructId,
    multimap_mirror: StructId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };
    let props = vec![
        decl(&mut vm, "PoolManager", o.clone()),
        decl(&mut vm, "PoolIndexInManager", byte.clone()),
        decl(&mut vm, "PoolGUID", byte.clone()),
        decl(&mut vm, "Data", o.clone()),
    ];
    let reference = vm.space.classes.define_struct("Engine.Actor.ResourcePoolReference", None, props).unwrap();
    let props = vec![decl(&mut vm, "ArrayNum", PropKind::Int)];
    let array_mirror = vm.space.classes.define_struct("Core.Object.Array_Mirror", None, props).unwrap();
    let props = vec![
        decl(&mut vm, "Elements", PropKind::Struct(array_mirror)),
        decl(&mut vm, "NumFreeIndices", PropKind::Int),
    ];
    let sparse_mirror = vm.space.classes.define_struct("Core.Object.SparseArray_Mirror", None, props).unwrap();
    let props = vec![decl(&mut vm, "Elements", PropKind::Struct(sparse_mirror))];
    let set_mirror = vm.space.classes.define_struct("Core.Object.Set_Mirror", None, props).unwrap();
    let props = vec![decl(&mut vm, "Pairs", PropKind::Struct(set_mirror))];
    let multimap_mirror = vm.space.classes.define_struct("Core.Object.MultiMap_Mirror", None, props).unwrap();
    let props = vec![decl(&mut vm, "SourceComponent", o.clone()), decl(&mut vm, "AkPlayingId", PropKind::Int)];
    let ak_playing = vm.space.classes.define_struct("Engine.AkEvent.AkPlayingInfo", None, props).unwrap();
    let props = vec![
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "Base", o.clone()),
        decl(&mut vm, "WorldInfo", o.clone()),
        decl(&mut vm, "bHidden", PropKind::Bool),
        decl(&mut vm, "bNetDirty", PropKind::Bool),
        decl(&mut vm, "bSkipHiddenReplication", PropKind::Bool),
        decl(&mut vm, "Components", PropKind::Array(Box::new(o.clone()))),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "TimeSeconds", PropKind::Float), decl(&mut vm, "NetMode", byte.clone())];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), props).unwrap();
    let props = vec![decl(&mut vm, "bAttached", PropKind::Bool), decl(&mut vm, "Owner", o.clone())];
    vm.space.classes.define("Engine.PrimitiveComponent", Some(object), props).unwrap();
    let props = vec![
        decl(&mut vm, "HealthPool", PropKind::Struct(reference)),
        decl(&mut vm, "HealthVar", PropKind::Float),
        decl(&mut vm, "HealthMaxVar", PropKind::Float),
        decl(&mut vm, "DrivenVehicle", o.clone()),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), props).unwrap();
    let props = vec![decl(&mut vm, "DyingScream", PropKind::Struct(ak_playing))];
    let gbpawn = vm.space.classes.define("GearboxFramework.GearboxPawn", Some(pawn), props).unwrap();
    let props = vec![
        decl(&mut vm, "bGibbed", PropKind::Bool),
        decl(&mut vm, "bDidServerGibPawn", PropKind::Bool),
        decl(&mut vm, "MyDeathDef", o.clone()),
        decl(&mut vm, "DeathTime", PropKind::Float),
        decl(&mut vm, "ShieldArmor", PropKind::Struct(reference)),
        decl(&mut vm, "ShieldVar", PropKind::Int),
        decl(&mut vm, "ShieldMaxVar", PropKind::Int),
        decl(&mut vm, "BodyClass", o.clone()),
    ];
    let willow = vm.space.classes.define("WillowGame.WillowPawn", Some(gbpawn), props).unwrap();
    let props = vec![decl(&mut vm, "SpawnParent", o.clone())];
    let ai_pawn = vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow), props).unwrap();
    vm.space.classes.define("WillowGame.WillowAICranePawn", Some(ai_pawn), vec![]).unwrap();
    vm.space.classes.define("WillowGame.DeployableTurretActor", Some(ai_pawn), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(willow), vec![]).unwrap();
    let dmg_base = vm.space.classes.define("Engine.DamageType", Some(object), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowDmgSource_Explosive", Some(dmg_base), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowDmgSource_Bullet", Some(dmg_base), vec![]).unwrap();
    let gore_props = vec![
        decl(&mut vm, "HealthPctDamageThreshold", PropKind::Float),
        decl(&mut vm, "DamageTypeTrigger", o.clone()),
        decl(&mut vm, "DamageSourceTrigger", PropKind::Class { meta: dmg_base }),
    ];
    let gore_trigger = vm
        .space
        .classes
        .define_struct("WillowGame.BodyHitRegionDefinition.GoreTriggerData", None, gore_props)
        .unwrap();
    let death_props = vec![
        decl(&mut vm, "GibTriggers", PropKind::Array(Box::new(PropKind::Struct(gore_trigger)))),
        decl(&mut vm, "bCensorGibs", PropKind::Bool),
        decl(&mut vm, "BehaviorProviderDefinition", o.clone()),
    ];
    vm.space.classes.define("WillowGame.BodyClassDeathDefinition", Some(object), death_props).unwrap();
    let props = vec![decl(&mut vm, "bOnlyDisplayParentInfoWhileAttached", PropKind::Bool)];
    vm.space.classes.define("WillowGame.BodyClassDefinition", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "ResourcePools", o.clone()).with_array_dim(i32::from(ow_world::pools::POOL_SLOTS))];
    vm.space.classes.define("Engine.ResourcePoolManager", Some(object), props).unwrap();
    let props = vec![
        decl(&mut vm, "PoolGUID", byte),
        decl(&mut vm, "CurrentValue", PropKind::Float),
        decl(&mut vm, "MaxValue", PropKind::Float),
    ];
    vm.space.classes.define("Engine.ResourcePool", Some(object), props).unwrap();
    let floats: Vec<_> = ["OffsetTime", "RotTime", "FOVTime"].iter().map(|n| decl(&mut vm, n, PropKind::Float)).collect();
    let shake = vm.space.classes.define_struct("GearboxFramework.GearboxPlayerController.GearboxViewShakeInfo", None, floats).unwrap();
    let props = vec![decl(&mut vm, "bUsingGamepad", PropKind::Bool)];
    vm.space.classes.define("Engine.PlayerInput", Some(object), props).unwrap();
    let props = vec![
        decl(&mut vm, "PlayerInput", o.clone()),
        decl(&mut vm, "ForceFeedbackManager", o.clone()),
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
    ];
    let pc = vm.space.classes.define("Engine.PlayerController", Some(actor), props).unwrap();
    let props = vec![
        decl(&mut vm, "CurrentViewShake", PropKind::Struct(shake)),
        decl(&mut vm, "ShakeOffsetLength", PropKind::Float),
        decl(&mut vm, "ShakeRotLength", PropKind::Float),
        decl(&mut vm, "ShakeFOVLength", PropKind::Float),
        decl(&mut vm, "PlayerStats", o.clone()),
    ];
    vm.space.classes.define("WillowGame.WillowPlayerController", Some(pc), props).unwrap();
    let props = vec![decl(&mut vm, "Scale", PropKind::Float)];
    vm.space.classes.define("Test.ToyWaveform", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "GoreLevel", PropKind::Int)];
    let game_info = vm.space.classes.define("Engine.GameInfo", Some(actor), props).unwrap();
    let props = vec![decl(&mut vm, "GlobalCombatMusicManager", o.clone())];
    vm.space.classes.define("WillowGame.WillowGameInfo", Some(game_info), props).unwrap();
    let props = vec![decl(&mut vm, "TheTargetableList", o.clone())];
    vm.space.classes.define("Engine.GearboxEngineGlobals", Some(object), props).unwrap();
    let props = vec![
        decl(&mut vm, "FullTargetableList", PropKind::Array(Box::new(o))),
        decl(&mut vm, "TargetableAllegianceMap", PropKind::Struct(multimap_mirror)),
    ];
    vm.space.classes.define("Engine.TargetableList", Some(object), props).unwrap();
    ow_world::actors::add_empty_scene(&mut vm).unwrap();
    Fx { vm, reference, shake, gore_trigger, ak_playing, array_mirror, sparse_mirror, set_mirror, multimap_mirror }
}

fn fx() -> Fx {
    fx_in(ParityMode::Off)
}

impl Fx {
    fn class(&self, path: &str) -> ClassId {
        self.vm.space.classes.by_path(path).unwrap()
    }

    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.class(path);
        let o = self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap();
        // An invalid pool reference where the class holds one (index and GUID 255).
        for field in ["HealthPool", "ShieldArmor"] {
            if self.vm.space.prop(c, field).is_some() {
                let v = ow_world::pools::ref_value(&self.vm.space, self.reference, ow_world::pools::PoolRef::INVALID).unwrap();
                self.set(o, field, v);
            }
        }
        o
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

    fn marks(&self) -> (u64, u64, u64, u64, usize) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads(), vm.space.names.len())
    }
}

fn not_read(e: VmError) -> String {
    match e {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            n.what.to_string()
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
}

/// Test 2: `TraceComponent`.
#[test]
fn trace_component_s_cases() {
    let mut x = fx();
    let actor = x.make("Engine.Actor");
    let c = x.make("Engine.PrimitiveComponent");
    x.set(c, "Owner", Value::Object(Some(actor)));
    assert!(!trace_answer(&mut x.vm, actor, None).unwrap(), "no component");
    assert!(!trace_answer(&mut x.vm, actor, Some(c)).unwrap(), "bAttached clear");
    x.set(c, "bAttached", Value::Bool(true));
    match trace_answer(&mut x.vm, actor, Some(c)).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(n.what.as_ref(), ow_world::world::bounding_cylinder::REFUSAL_L, "unknown: refusal L"),
        other => panic!("{other:?}"),
    }
    ow_world::actors::publish_attach(&mut x.vm, c, actor).unwrap();
    let other = x.make("Engine.Actor");
    let before = x.marks();
    // Review of #804, item 1: recorded under another owner is refusal L, as GetBoundingCylinder answers it.
    match trace_answer(&mut x.vm, other, Some(c)).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(n.what.as_ref(), ow_world::world::bounding_cylinder::REFUSAL_L, "another owner"),
        other => panic!("{other:?}"),
    }
    match trace_answer(&mut x.vm, actor, Some(c)).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}");
            assert_eq!(n.what.as_ref(), TRACE_LINE_CHECK);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(x.marks(), before, "write-free");
    // The hub's ruling: with the setting on, the attached component is a logged miss.
    enable_trace_component_miss(&mut x.vm).unwrap();
    let logged = x.vm.log.len();
    assert!(!trace_answer(&mut x.vm, actor, Some(c)).unwrap());
    assert_eq!(x.vm.log[logged..], [TRACE_MISS_LINE.to_string()]);
    assert!(!trace_answer(&mut x.vm, actor, None).unwrap(), "unchanged without a component");
    assert_eq!(x.vm.log.len(), logged + 1, "only the attached case logs");
    // Review of #804, item 1: a stale entry (an Owner write after publication, even of the same owner) is refusal L,
    // also with the miss setting on, and logs nothing.
    x.set(c, "Owner", Value::Object(Some(actor)));
    match trace_answer(&mut x.vm, actor, Some(c)).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(n.what.as_ref(), ow_world::world::bounding_cylinder::REFUSAL_L, "stale"),
        other => panic!("{other:?}"),
    }
    assert_eq!(x.vm.log.len(), logged + 1, "the stale refusal logs nothing");
    let mut r = fx_in(ParityMode::Reference);
    assert!(matches!(enable_trace_component_miss(&mut r.vm), Err(VmError::Registration { .. })));
}

/// Test 3: `TryFullBodyGib` early gates, `GibTriggers` scan, `DeathTime` window, and `FullBodyGib` execution on
/// `WillowAIPawn` / `WillowAICranePawn` / `DeployableTurretActor` (`NATIVE_TRY_FULL_BODY_GIB.md` §1 & §1.5).
#[test]
fn try_full_body_gib_s_cases() {
    use std::cell::Cell;

    let mut x = fx();
    let dying_calls = Rc::new(Cell::new(0u32));
    let dying_calls_c = Rc::clone(&dying_calls);
    let willow_cls = x.class("WillowGame.WillowPawn");
    let check_fn = x
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(willow_cls),
        )
        .unwrap();
    x.vm.declare_method(willow_cls, "CheckGoToDyingState", None, check_fn).unwrap();
    x.vm.register_native(
        "WillowPawn.CheckGoToDyingState()",
        Rc::new(move |_| {
            dying_calls_c.set(dying_calls_c.get() + 1);
            Ok(Value::None)
        }),
    )
    .unwrap();

    let ai = x.make("WillowGame.WillowAIPawn");
    let world = x.make("Engine.WorldInfo");
    x.set(world, "TimeSeconds", Value::Float(10.0));
    x.set(ai, "WorldInfo", Value::Object(Some(world)));

    // 1. No MyDeathDef -> false, write-free.
    let before = x.marks();
    assert!(!try_full_body_gib(&mut x.vm, ai, 100.0, None, None, None).unwrap(), "no MyDeathDef: false");
    assert_eq!(x.marks(), before);

    // 2. Alive pawn -> false, write-free even if MyDeathDef is unloaded (stand-in short of slots).
    let death_cls = x.class("WillowGame.BodyClassDeathDefinition");
    let unloaded_death = x.vm.space.alloc_stand_in(death_cls, "UnloadedDeath", Origin::Default { class: death_cls }).unwrap();
    x.set(ai, "MyDeathDef", Value::Object(Some(unloaded_death)));
    x.set(ai, "HealthVar", Value::Float(50.0));
    x.set(ai, "HealthMaxVar", Value::Float(100.0));
    let before = x.marks();
    assert!(!try_full_body_gib(&mut x.vm, ai, 100.0, None, None, None).unwrap(), "alive: false");
    assert_eq!(x.marks(), before);

    // Dead with unloaded MyDeathDef -> NotRead, write-free.
    x.set(ai, "HealthVar", Value::Float(0.0));
    let before = x.marks();
    assert!(not_read(try_full_body_gib(&mut x.vm, ai, 100.0, None, None, None).unwrap_err()).contains("not loaded"));
    assert_eq!(x.marks(), before);

    // 3. Dead with empty GibTriggers -> false, write-free.
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    let before = x.marks();
    assert!(!try_full_body_gib(&mut x.vm, ai, 100.0, None, None, None).unwrap(), "empty GibTriggers: false");
    assert_eq!(x.marks(), before);

    // 4. GibTriggers threshold, DamageTypeTrigger, DamageSourceTrigger (including subclass match), and MaxHealth <= 0.
    let dmg_base = x.class("Engine.DamageType");
    let dmg_explosive = x.class("WillowGame.WillowDmgSource_Explosive");
    let dmg_bullet = x.class("WillowGame.WillowDmgSource_Bullet");
    let dt_explosive = x.make("Core.Object");
    let dt_other = x.make("Core.Object");
    let gore_ty = x.gore_trigger;
    let trigger = move |thresh: f32, dt: Option<ObjRef>, src: Option<ClassId>| {
        Value::Struct(Rc::new(StructValue {
            ty: gore_ty,
            fields: vec![Value::Float(thresh), Value::Object(dt), Value::Class(src)],
        }))
    };
    x.set(
        death,
        "GibTriggers",
        Value::Array(Rc::new(vec![trigger(0.75, Some(dt_explosive), Some(dmg_base))])),
    );
    x.set(ai, "DeathTime", Value::Float(10.0));

    // Below threshold (50 / 100 = 0.5 < 0.75) -> false.
    assert!(!try_full_body_gib(&mut x.vm, ai, 50.0, None, Some(dmg_explosive), Some(dt_explosive)).unwrap());
    // Wrong DamageTypeTrigger -> false.
    assert!(!try_full_body_gib(&mut x.vm, ai, 90.0, None, Some(dmg_explosive), Some(dt_other)).unwrap());
    // Wrong DamageSourceTrigger (require Explosive, pass Bullet) -> false.
    x.set(
        death,
        "GibTriggers",
        Value::Array(Rc::new(vec![trigger(0.75, Some(dt_explosive), Some(dmg_explosive))])),
    );
    assert!(!try_full_body_gib(&mut x.vm, ai, 90.0, None, Some(dmg_bullet), Some(dt_explosive)).unwrap());

    // Matching subclass trigger (require DamageType base, pass Explosive) + DeathTime mismatch (FFYL) -> false, write-free.
    x.set(
        death,
        "GibTriggers",
        Value::Array(Rc::new(vec![trigger(0.75, Some(dt_explosive), Some(dmg_base))])),
    );
    x.set(ai, "DeathTime", Value::Float(0.0));
    let before = x.marks();
    assert!(!try_full_body_gib(&mut x.vm, ai, 90.0, None, Some(dmg_explosive), Some(dt_explosive)).unwrap());
    assert_eq!(x.marks(), before);
    assert_eq!(dying_calls.get(), 0);

    // Matching trigger + same-frame DeathTime on WillowAIPawn -> executes §1.5 FullBodyGib and returns true!
    x.set(ai, "DeathTime", Value::Float(10.0));
    assert!(try_full_body_gib(&mut x.vm, ai, 90.0, None, Some(dmg_explosive), Some(dt_explosive)).unwrap());
    assert_eq!(x.get(ai, "bGibbed"), Value::Bool(true));
    assert_eq!(x.get(ai, "bHidden"), Value::Bool(true));
    assert_eq!(x.get(ai, "bDidServerGibPawn"), Value::Bool(true));
    assert_eq!(x.get(ai, "bNetDirty"), Value::Bool(true));
    assert_eq!(x.get(ai, "bSkipHiddenReplication"), Value::Bool(true));
    assert_eq!(dying_calls.get(), 1);

    // Calling again once bGibbed == true returns true immediately with zero writes and no second CheckGoToDyingState.
    let before = x.marks();
    assert!(try_full_body_gib(&mut x.vm, ai, 1.0, None, None, None).unwrap(), "gibbed: true");
    assert_eq!(x.marks(), before);
    assert_eq!(dying_calls.get(), 1);

    // MaxHealth <= 0 uses damage_ratio = 1.0 (matches threshold 1.0) on WillowAICranePawn & DeployableTurretActor.
    x.set(death, "GibTriggers", Value::Array(Rc::new(vec![trigger(1.0, None, None)])));
    for cls in ["WillowGame.WillowAICranePawn", "WillowGame.DeployableTurretActor"] {
        let p = x.make(cls);
        x.set(p, "WorldInfo", Value::Object(Some(world)));
        x.set(p, "MyDeathDef", Value::Object(Some(death)));
        x.set(p, "HealthVar", Value::Float(0.0));
        x.set(p, "HealthMaxVar", Value::Float(0.0));
        x.set(p, "DeathTime", Value::Float(10.0));
        assert!(try_full_body_gib(&mut x.vm, p, 1.0, None, None, None).unwrap(), "{cls} gibs");
        assert_eq!(x.get(p, "bGibbed"), Value::Bool(true));
        assert_eq!(x.get(p, "bHidden"), Value::Bool(true));
    }

    // bDidServerGibPawn == true skips eligibility test even while alive and executes FullBodyGib.
    let srv = x.make("WillowGame.WillowAIPawn");
    x.set(srv, "WorldInfo", Value::Object(Some(world)));
    x.set(srv, "MyDeathDef", Value::Object(Some(death)));
    x.set(srv, "HealthVar", Value::Float(100.0));
    x.set(srv, "bDidServerGibPawn", Value::Bool(true));
    assert!(try_full_body_gib(&mut x.vm, srv, 1.0, None, None, None).unwrap());
    assert_eq!(x.get(srv, "bGibbed"), Value::Bool(true));
}

/// §1.5 `FullBodyGib` preflight, edge cases, `OnDeathGib` dispatch, `SetHidden` / `HeadlessPresentation`,
/// `TheTargetableList`, `DyingScream`, `NM_Client`, `PlayerStats` R2 refusal, and gore censorship.
#[test]
fn try_full_body_gib_execution_preflight_and_edge_cases() {
    use std::cell::{Cell, RefCell};

    fn install_check_dying(x: &mut Fx) -> Rc<Cell<u32>> {
        let calls = Rc::new(Cell::new(0u32));
        let calls_c = Rc::clone(&calls);
        let willow_cls = x.class("WillowGame.WillowPawn");
        let check_fn = x
            .vm
            .declare_function(
                FunctionDecl::native(
                    ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                    "WillowPawn.CheckGoToDyingState()",
                )
                .with_owner(willow_cls),
            )
            .unwrap();
        x.vm.declare_method(willow_cls, "CheckGoToDyingState", None, check_fn).unwrap();
        x.vm.register_native(
            "WillowPawn.CheckGoToDyingState()",
            Rc::new(move |_| {
                calls_c.set(calls_c.get() + 1);
                Ok(Value::None)
            }),
        )
        .unwrap();
        calls
    }

    fn make_multimap(x: &Fx, array_num: i32, num_free: i32) -> Value {
        let arr = Value::Struct(Rc::new(StructValue { ty: x.array_mirror, fields: vec![Value::Int(array_num)] }));
        let sparse = Value::Struct(Rc::new(StructValue {
            ty: x.sparse_mirror,
            fields: vec![arr, Value::Int(num_free)],
        }));
        let set = Value::Struct(Rc::new(StructValue { ty: x.set_mirror, fields: vec![sparse] }));
        Value::Struct(Rc::new(StructValue { ty: x.multimap_mirror, fields: vec![set] }))
    }

    fn make_scream(x: &Fx, comp: Option<ObjRef>, id: i32) -> Value {
        Value::Struct(Rc::new(StructValue {
            ty: x.ak_playing,
            fields: vec![Value::Object(comp), Value::Int(id)],
        }))
    }

    // 1. Non-empty Components with HeadlessPresentation OFF -> NotPorted write-free; ON -> commits & logs.
    let mut x = fx();
    let calls = install_check_dying(&mut x);
    let world = x.make("Engine.WorldInfo");
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    let comp = x.make("Engine.PrimitiveComponent");
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "bDidServerGibPawn", Value::Bool(true));
    x.set(ai, "Components", Value::Array(Rc::new(vec![Value::Object(Some(comp))])));
    let before = x.marks();
    let log_len = x.vm.log.len();
    match try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(n.missing, Missing::NotPorted, "{n}"),
        other => panic!("expected NotPorted, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "write-free on SetHidden NotPorted");
    assert_eq!(x.vm.log.len(), log_len, "no log on preflight refusal");

    crate::bleed_natives::enable_headless_presentation(&mut x.vm).unwrap();
    let log_len = x.vm.log.len();
    assert!(try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap());
    assert_eq!(x.get(ai, "bHidden"), Value::Bool(true));
    assert_eq!(x.get(ai, "bGibbed"), Value::Bool(true));
    assert_eq!(x.vm.log[log_len..], [crate::bleed_natives::SET_HIDDEN_HEADLESS_LINE.to_string()]);
    assert_eq!(calls.get(), 1);

    // 2. Active DyingScream: NotPorted write-free under EITHER HeadlessPresentation setting (do not clear under 2026-12-04-05);
    //    empty DyingScream (SourceComponent == None or AkPlayingId == 0) is an exact native no-op.
    let mut x = fx();
    install_check_dying(&mut x);
    let world = x.make("Engine.WorldInfo");
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    let ak_comp = x.make("Core.Object");
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "bDidServerGibPawn", Value::Bool(true));
    x.set(ai, "DyingScream", make_scream(&x, Some(ak_comp), 42));
    let before = x.marks();
    match try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), GIB_DYING_SCREAM_NOT_PORTED);
        }
        other => panic!("expected NotPorted, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "write-free on DyingScream NotPorted (HeadlessPresentation OFF)");

    crate::bleed_natives::enable_headless_presentation(&mut x.vm).unwrap();
    let before = x.marks();
    match try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), GIB_DYING_SCREAM_NOT_PORTED);
        }
        other => panic!("expected NotPorted with HeadlessPresentation ON too, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "write-free on DyingScream NotPorted (HeadlessPresentation ON)");
    assert_eq!(x.get(ai, "DyingScream"), make_scream(&x, Some(ak_comp), 42));
    // Empty DyingScream (AkPlayingId == 0) is an exact native no-op and succeeds.
    x.set(ai, "DyingScream", make_scream(&x, Some(ak_comp), 0));
    assert!(try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap());

    // 3. WorldInfo.NetMode == NM_Client (3): does NOT set bDidServerGibPawn or bSkipHiddenReplication.
    let mut x = fx();
    install_check_dying(&mut x);
    let world = x.make("Engine.WorldInfo");
    x.set(world, "TimeSeconds", Value::Float(5.0));
    x.set(world, "NetMode", Value::Byte(NM_CLIENT));
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    x.set(
        death,
        "GibTriggers",
        Value::Array(Rc::new(vec![Value::Struct(Rc::new(StructValue {
            ty: x.gore_trigger,
            fields: vec![Value::Float(0.5), Value::Object(None), Value::Class(None)],
        }))])),
    );
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "HealthVar", Value::Float(0.0));
    x.set(ai, "HealthMaxVar", Value::Float(100.0));
    x.set(ai, "DeathTime", Value::Float(5.0));
    assert!(try_full_body_gib(&mut x.vm, ai, 80.0, None, None, None).unwrap());
    assert_eq!(x.get(ai, "bGibbed"), Value::Bool(true));
    assert_eq!(x.get(ai, "bHidden"), Value::Bool(true));
    assert_eq!(x.get(ai, "bDidServerGibPawn"), Value::Bool(false));
    assert_eq!(x.get(ai, "bSkipHiddenReplication"), Value::Bool(false));

    // 4. InstigatedBy WillowPlayerController.PlayerStats != None -> NotRead write-free even with HeadlessPresentation.
    let mut x = fx();
    install_check_dying(&mut x);
    crate::bleed_natives::enable_headless_presentation(&mut x.vm).unwrap();
    let world = x.make("Engine.WorldInfo");
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    let pc = x.make("WillowGame.WillowPlayerController");
    let stats = x.make("Core.Object");
    x.set(pc, "PlayerStats", Value::Object(Some(stats)));
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "bDidServerGibPawn", Value::Bool(true));
    let before = x.marks();
    assert_eq!(not_read(try_full_body_gib(&mut x.vm, ai, 10.0, Some(pc), None, None).unwrap_err()), GIB_PLAYER_STATS_NOT_READ);
    assert_eq!(x.marks(), before, "write-free on PlayerStats NotRead");
    // Unloaded non-WillowPlayerController InstigatedBy is never dereferenced (residency-only-on-dereference).
    let cold_ctrl = x.make("Engine.PlayerController");
    x.vm.space.heap.get_mut(cold_ctrl).unwrap().slots.clear();
    let ai_cold_ctrl = x.make("WillowGame.WillowAIPawn");
    x.set(ai_cold_ctrl, "WorldInfo", Value::Object(Some(world)));
    x.set(ai_cold_ctrl, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai_cold_ctrl, "bDidServerGibPawn", Value::Bool(true));
    assert!(try_full_body_gib(&mut x.vm, ai_cold_ctrl, 10.0, Some(cold_ctrl), None, None).unwrap());
    // Unloaded WillowPlayerController InstigatedBy IS dereferenced for PlayerStats -> NotRead write-free.
    let cold_wpc = x.make("WillowGame.WillowPlayerController");
    x.vm.space.heap.get_mut(cold_wpc).unwrap().slots.clear();
    let ai_cold_wpc = x.make("WillowGame.WillowAIPawn");
    x.set(ai_cold_wpc, "WorldInfo", Value::Object(Some(world)));
    x.set(ai_cold_wpc, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai_cold_wpc, "bDidServerGibPawn", Value::Bool(true));
    let before = x.marks();
    let err_cold_wpc = try_full_body_gib(&mut x.vm, ai_cold_wpc, 10.0, Some(cold_wpc), None, None).unwrap_err();
    assert!(matches!(err_cold_wpc, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_cold_wpc:?}");
    assert_eq!(x.marks(), before, "write-free on unloaded WillowPlayerController");
    // PlayerStats == None -> clean no-op and succeeds.
    x.set(pc, "PlayerStats", Value::Object(None));
    assert!(try_full_body_gib(&mut x.vm, ai, 10.0, Some(pc), None, None).unwrap());

    // 5. TheTargetableList: empty list + empty map -> no-op; non-empty list or map -> NotRead write-free.
    let mut x = fx();
    install_check_dying(&mut x);
    crate::bleed_natives::enable_headless_presentation(&mut x.vm).unwrap();
    let globals = x.make("Engine.GearboxEngineGlobals");
    let tl = x.make("Engine.TargetableList");
    x.set(globals, "TheTargetableList", Value::Object(Some(tl)));
    let q = x.vm.add_service(ow_world::query::WorldQuery::default()).unwrap();
    q.borrow_mut().set_globals(globals);
    let world = x.make("Engine.WorldInfo");
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "bDidServerGibPawn", Value::Bool(true));

    // Populated FullTargetableList -> NotRead write-free.
    let target = x.make("Core.Object");
    x.set(tl, "FullTargetableList", Value::Array(Rc::new(vec![Value::Object(Some(target))])));
    let before = x.marks();
    assert_eq!(not_read(try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err()), GIB_TARGETABLE_LIST_NOT_READ);
    assert_eq!(x.marks(), before);

    // Empty FullTargetableList + populated TargetableAllegianceMap -> NotRead write-free.
    x.set(tl, "FullTargetableList", Value::Array(Rc::new(vec![])));
    x.set(tl, "TargetableAllegianceMap", make_multimap(&x, 2, 1));
    let before = x.marks();
    assert_eq!(not_read(try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err()), GIB_TARGETABLE_MAP_NOT_READ);
    assert_eq!(x.marks(), before);

    // Both empty (ArrayNum == NumFreeIndices) -> succeeds!
    x.set(tl, "TargetableAllegianceMap", make_multimap(&x, 2, 2));
    assert!(try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap());
    assert_eq!(x.get(ai, "bGibbed"), Value::Bool(true));

    // 6. OnDeathGib BehaviorEvent dispatch (and post-OnDeathGib live re-check carrying after_partial_writes).
    let mut x = fx();
    install_check_dying(&mut x);
    let recorded: Rc<RefCell<Vec<crate::death::BehaviorEvent>>> = Rc::new(RefCell::new(Vec::new()));
    let recorded_c = Rc::clone(&recorded);
    let st = x.vm.add_service(crate::hit::CombatState::default()).unwrap();
    st.borrow_mut().on_behavior_event = Some(Rc::new(move |vm, ev| {
        // bGibbed must already be true before OnDeathGib runs (§1.5 steps 4 -> 5).
        let cls = vm.space.heap.get(ev.pawn).unwrap().class;
        let p = vm.space.prop(cls, "bGibbed").unwrap();
        assert_eq!(vm.space.read(ev.pawn, PropAddr::scalar(p)).unwrap(), &Value::Bool(true));
        recorded_c.borrow_mut().push(ev.clone());
        Ok(())
    }));
    let world = x.make("Engine.WorldInfo");
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    let bpd = x.make("Core.Object");
    x.set(death, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    let pc = x.make("WillowGame.WillowPlayerController");
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "bDidServerGibPawn", Value::Bool(true));
    assert!(try_full_body_gib(&mut x.vm, ai, 10.0, Some(pc), None, None).unwrap());
    let evs = recorded.borrow();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].pawn, ai);
    assert_eq!(evs[0].definition, Some(death));
    assert_eq!(evs[0].killer, Some(pc));
    assert_eq!(evs[0].name, "OnDeathGib");
    assert!(!evs[0].broadcast);
    drop(evs);

    // OnDeathGib raising NotYet after bGibbed = true carries after_partial_writes.
    let ai2 = x.make("WillowGame.WillowAIPawn");
    x.set(ai2, "WorldInfo", Value::Object(Some(world)));
    x.set(ai2, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai2, "bDidServerGibPawn", Value::Bool(true));
    st.borrow_mut().on_behavior_event = Some(Rc::new(|_, _| Err(NotYet::not_ported("synthetic gib behavior", RECORD_TRY_GIB).into())));
    let err = try_full_body_gib(&mut x.vm, ai2, 10.0, None, None, None).unwrap_err();
    assert!(err.to_string().contains("stopped after partial writes:"), "{err}");
    assert_eq!(x.get(ai2, "bGibbed"), Value::Bool(true));

    // 7. Gore censorship (branch-scoped preflight + censored after_partial_writes; #892 §1.5 & §4 item 4):
    // Default__GameInfo.GoreLevel > 0 && MyDeathDef.bCensorGibs == true -> even with non-empty Components +
    // HeadlessPresentation OFF, populated TheTargetableList, and active DyingScream, preflight does NOT reject;
    // skips bGibbed/OnDeathGib/SetHidden/TheTargetableList/DyingScream, sets off-client replication flags, calls
    // CheckGoToDyingState() once, and returns false.
    let mut x = fx();
    let calls = install_check_dying(&mut x);
    let gi_cls = x.class("Engine.GameInfo");
    let gi_cdo = x.vm.space.alloc(gi_cls, "Default__GameInfo", None, Origin::Default { class: gi_cls }).unwrap();
    x.set(gi_cdo, "GoreLevel", Value::Int(1));
    let globals = x.make("Engine.GearboxEngineGlobals");
    let tl = x.make("Engine.TargetableList");
    let target = x.make("Core.Object");
    x.set(tl, "FullTargetableList", Value::Array(Rc::new(vec![Value::Object(Some(target))])));
    x.set(globals, "TheTargetableList", Value::Object(Some(tl)));
    let q = x.vm.add_service(ow_world::query::WorldQuery::default()).unwrap();
    q.borrow_mut().set_globals(globals);
    let world = x.make("Engine.WorldInfo");
    x.set(world, "TimeSeconds", Value::Float(7.0));
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    x.set(death, "bCensorGibs", Value::Bool(true));
    x.set(
        death,
        "GibTriggers",
        Value::Array(Rc::new(vec![Value::Struct(Rc::new(StructValue {
            ty: x.gore_trigger,
            fields: vec![Value::Float(0.5), Value::Object(None), Value::Class(None)],
        }))])),
    );
    let comp = x.make("Core.Object");
    let ak_comp = x.make("Core.Object");
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "Components", Value::Array(Rc::new(vec![Value::Object(Some(comp))])));
    x.set(ai, "DyingScream", make_scream(&x, Some(ak_comp), 99));
    x.set(ai, "HealthVar", Value::Float(0.0));
    x.set(ai, "HealthMaxVar", Value::Float(100.0));
    x.set(ai, "DeathTime", Value::Float(7.0));
    assert!(!try_full_body_gib(&mut x.vm, ai, 80.0, None, None, None).unwrap(), "censored returns false");
    assert_eq!(x.get(ai, "bGibbed"), Value::Bool(false));
    assert_eq!(x.get(ai, "bHidden"), Value::Bool(false));
    assert_eq!(x.get(ai, "DyingScream"), make_scream(&x, Some(ak_comp), 99));
    assert_eq!(x.get(ai, "bDidServerGibPawn"), Value::Bool(true));
    assert_eq!(x.get(ai, "bNetDirty"), Value::Bool(true));
    assert_eq!(x.get(ai, "bSkipHiddenReplication"), Value::Bool(true));
    assert_eq!(calls.get(), 1);

    // Censored path: error inside CheckGoToDyingState() after off-client replication flags carries after_partial_writes.
    let mut x = fx();
    let gi_cls = x.class("Engine.GameInfo");
    let gi_cdo = x.vm.space.alloc(gi_cls, "Default__GameInfo", None, Origin::Default { class: gi_cls }).unwrap();
    x.set(gi_cdo, "GoreLevel", Value::Int(1));
    let willow_cls = x.class("WillowGame.WillowPawn");
    let check_fn = x
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(willow_cls),
        )
        .unwrap();
    x.vm.declare_method(willow_cls, "CheckGoToDyingState", None, check_fn).unwrap();
    x.vm.register_native(
        "WillowPawn.CheckGoToDyingState()",
        Rc::new(|_| Err(NotYet::not_ported("censored dying state error", RECORD_TRY_GIB).into())),
    )
    .unwrap();
    let world = x.make("Engine.WorldInfo");
    x.set(world, "TimeSeconds", Value::Float(7.0));
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    x.set(death, "bCensorGibs", Value::Bool(true));
    x.set(
        death,
        "GibTriggers",
        Value::Array(Rc::new(vec![Value::Struct(Rc::new(StructValue {
            ty: x.gore_trigger,
            fields: vec![Value::Float(0.5), Value::Object(None), Value::Class(None)],
        }))])),
    );
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "HealthVar", Value::Float(0.0));
    x.set(ai, "HealthMaxVar", Value::Float(100.0));
    x.set(ai, "DeathTime", Value::Float(7.0));
    let err = try_full_body_gib(&mut x.vm, ai, 80.0, None, None, None).unwrap_err();
    assert!(err.to_string().contains("stopped after partial writes:"), "{err}");
    assert_eq!(x.get(ai, "bDidServerGibPawn"), Value::Bool(true));
}

/// `WillowPlayerPawn` never gibs when triggered: dispatches script `CheckGoToDyingState()` twice in sequence with
/// state-aware resolution (separate starting-state fixtures, including state transition during the first dispatch),
/// early-returns before validating `bDidServerGibPawn` / args 0..3 through the native entry point, marks post-write
/// `NotYet` with `after_partial_writes`, and keeps `ParityMode::Reference` unbound with zero shadows in Off.
#[test]
fn try_full_body_gib_player_override_and_reference_mode() {
    use std::cell::RefCell;

    // 1. Native entry point early returns (bGibbed == true / MyDeathDef == None) happen BEFORE validating args 0..3 or
    //    bDidServerGibPawn (#892 §1.4 & §4 item 1).
    let mut x0 = fx();
    let obj_cls0 = x0.class("Core.Object");
    let w_cls0 = x0.class("WillowGame.WillowPawn");
    let param = |vm: &mut Vm, name: &str, kind: PropKind| {
        PropertyDecl::new(vm.space.names.intern(name), kind).with_flags(PropertyDecl::PARAM)
    };
    let params0 = vec![
        param(&mut x0.vm, "Damage", PropKind::Float),
        param(&mut x0.vm, "InstigatedBy", PropKind::Object { class: obj_cls0 }),
        param(&mut x0.vm, "DamageType", PropKind::Class { meta: obj_cls0 }),
        param(&mut x0.vm, "DamageTypeDefinition", PropKind::Object { class: obj_cls0 }),
    ];
    let fn_gib0 = x0
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse(TRY_FULL_BODY_GIB).unwrap(),
                "WillowPawn.TryFullBodyGib(float,object,class,object,vector,vector)",
            )
            .with_owner(w_cls0)
            .with_params(params0),
        )
        .unwrap();
    register(&mut x0.vm).unwrap();
    // Minimal receiver declaring ONLY bGibbed and MyDeathDef (no bDidServerGibPawn): early returns still succeed
    // write-free even with non-finite Damage (NaN).
    let min_props = vec![
        PropertyDecl::new(x0.vm.space.names.intern("bGibbed"), PropKind::Bool),
        PropertyDecl::new(x0.vm.space.names.intern("MyDeathDef"), PropKind::Object { class: obj_cls0 }),
    ];
    let min_cls = x0.vm.space.classes.define("Test.MinimalGibPawn", Some(obj_cls0), min_props).unwrap();
    let p_gibbed = x0.vm.space.alloc(min_cls, "MinGibbed", None, Origin::Runtime).unwrap();
    x0.set(p_gibbed, "bGibbed", Value::Bool(true));
    let before = x0.marks();
    let res = x0
        .vm
        .call(fn_gib0, Some(p_gibbed), vec![Value::Float(f32::NAN), Value::Object(None), Value::Class(None), Value::Object(None)])
        .unwrap()
        .ret;
    assert_eq!(res, Value::Bool(true));
    assert_eq!(x0.marks(), before);
    let p_no_def = x0.vm.space.alloc(min_cls, "MinNoDef", None, Origin::Runtime).unwrap();
    let before = x0.marks();
    let res = x0
        .vm
        .call(fn_gib0, Some(p_no_def), vec![Value::Float(f32::NAN), Value::Object(None), Value::Class(None), Value::Object(None)])
        .unwrap()
        .ret;
    assert_eq!(res, Value::Bool(false));
    assert_eq!(x0.marks(), before);

    // 2a/2b/2c/2d. Real packaged state frames (`GotoState` + `ow_vm::states::find_loaded_event`):
    //   - 2a: WillowPlayerPawn starting outside state `injured` -> first CheckGoToDyingState calls GotoState('Dying'),
    //         second observes 'Dying' (2 dispatches, bGibbed stays false, returns false).
    //   - 2b: WillowPlayerPawn starting in state `injured` -> dispatches injured.CheckGoToDyingState twice.
    //   - 2c: State cleared (`GotoState('')`) during first dispatch -> second dispatch re-resolves to base class method.
    //   - 2d (Sol r1 MED 3): Child state `SubInjured` extending `injured` (which does NOT override CheckGoToDyingState)
    //         resolves parent state `injured.CheckGoToDyingState` via `ow_vm::states::find_loaded_event` on BOTH
    //         WillowPlayerPawn (twice) and WillowAIPawn (once).
    {
        use std::sync::atomic::{AtomicU32, Ordering};
        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::{Export, ints};
        use ow_package::testkit::reflect::{toy_array_of, toy_struct};
        use ow_package::testkit::script::{CPF_OPT, CPF_PARM, FunctionSpec, Param, ScriptToy};

        const NATIVE: u32 = 0x400;
        const VIRTUAL: u32 = 0x20000;
        let opt = |kind: &'static str, name: &'static str| Param {
            kind: kind.to_string(),
            name: name.to_string(),
            flags: CPF_PARM | CPF_OPT,
            type_ref: 0,
        };
        static STATE_DIR_SEQ: AtomicU32 = AtomicU32::new(0);
        let code_free_state = |t: &mut ScriptToy, owner: i32, name: &str, parent: i32| -> i32 {
            let mut payload = ints(&[0]);
            payload.extend_from_slice(&t.none);
            payload.extend_from_slice(&ints(&[0, parent, 0, 0, 0, 0, 0]));
            payload.extend_from_slice(&ints(&[0, 0]));
            payload.extend_from_slice(&0u32.to_le_bytes());
            payload.extend_from_slice(&ow_vm::states::NO_LABEL_TABLE.to_le_bytes());
            payload.extend_from_slice(&0u16.to_le_bytes());
            payload.extend_from_slice(&ints(&[0]));
            let mut export = Export::new(t.import("State"), name, payload);
            export.outer = owner;
            export.super_ = parent;
            t.p.add_export_with(export)
        };
        let empty_script = |t: &mut ScriptToy, owner: i32, name: &str| {
            t.function(owner, name, &[], None, &[], &FunctionSpec::new(NATIVE | VIRTUAL, name), |_| None);
        };

        let build_packaged_vm = || -> (Vm, std::path::PathBuf) {
            let mut t = ScriptToy::with_imports(&[
                "Class",
                "Function",
                "State",
                "ScriptStruct",
                "IntProperty",
                "FloatProperty",
                "BoolProperty",
                "NameProperty",
                "ByteProperty",
                "ObjectProperty",
                "ArrayProperty",
                "StructProperty",
                "ClassProperty",
            ]);
            let object = t.class("Object", 0);
            let mut goto = FunctionSpec::new(NATIVE, "GotoState");
            goto.native = 113;
            let goto_params = [
                opt("Name", "NewState"),
                opt("Name", "Label"),
                opt("Bool", "bForceEvents"),
                opt("Bool", "bKeepStack"),
            ];
            t.function(object, "GotoState", &goto_params, None, &[], &goto, |_| None);

            let ak_playing = toy_struct(&mut t, object, "AkPlayingInfo", None);
            t.prop("Object", ak_playing, "SourceComponent", 0, object);
            t.prop("Int", ak_playing, "AkPlayingId", 0, 0);

            let world_info = t.class("WorldInfo", object);
            t.prop("Float", world_info, "TimeSeconds", 0, 0);
            t.prop("Byte", world_info, "NetMode", 0, 0);

            let death_def = t.class("BodyClassDeathDefinition", object);
            t.prop("Bool", death_def, "bCensorGibs", 0, 0);
            t.prop("Object", death_def, "BehaviorProviderDefinition", 0, object);

            let pawn = t.class("WillowPawn", object);
            t.prop("Object", pawn, "WorldInfo", 0, object);
            t.prop("Object", pawn, "MyDeathDef", 0, object);
            t.prop("Bool", pawn, "bGibbed", 0, 0);
            t.prop("Bool", pawn, "bDidServerGibPawn", 0, 0);
            t.prop("Bool", pawn, "bHidden", 0, 0);
            t.prop("Bool", pawn, "bNetDirty", 0, 0);
            t.prop("Bool", pawn, "bSkipHiddenReplication", 0, 0);
            t.prop("Float", pawn, "DeathTime", 0, 0);
            t.prop("Float", pawn, "HealthVar", 0, 0);
            t.prop("Float", pawn, "HealthMaxVar", 0, 0);
            toy_array_of(&mut t, pawn, "Components", "Object", object);
            t.prop("Struct", pawn, "DyingScream", 0, ak_playing);
            empty_script(&mut t, pawn, "CheckGoToDyingState");

            let player = t.class("WillowPlayerPawn", pawn);
            let _dying = code_free_state(&mut t, player, "Dying", 0);
            let injured = code_free_state(&mut t, player, "injured", 0);
            empty_script(&mut t, injured, "CheckGoToDyingState");
            let _sub_injured = code_free_state(&mut t, player, "SubInjured", injured);

            let ai = t.class("WillowAIPawn", pawn);
            let ai_injured = code_free_state(&mut t, ai, "injured", 0);
            empty_script(&mut t, ai_injured, "CheckGoToDyingState");
            let _ai_sub_injured = code_free_state(&mut t, ai, "SubInjured", ai_injured);

            // An unloaded helper class to exercise `vm.class_code_loads()` inside `marks`.
            let extra = t.class("ExtraLazyClass", object);
            empty_script(&mut t, extra, "Ping");

            let bytes = t.p.build();
            let dir = std::env::temp_dir().join(format!(
                "ow-combat-gib-states-{}-{}",
                std::process::id(),
                STATE_DIR_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let defs = DefStore::from_synthetic(
                &dir,
                &[("WillowGame.upk", bytes.as_slice())],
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
            ow_vm::natives_core::register(&mut vm).unwrap();
            let _ = vm.find_class("WillowGame.WorldInfo").unwrap();
            let _ = vm.find_class("WillowGame.BodyClassDeathDefinition").unwrap();
            let _ = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
            let _ = vm.find_class("WillowGame.WillowAIPawn").unwrap();
            // Load class code for WillowPawn/WillowPlayerPawn/WillowAIPawn so preflight is load-free.
            for cls_path in [
                "WillowGame.WillowPawn",
                "WillowGame.WillowPlayerPawn",
                "WillowGame.WillowAIPawn",
            ] {
                let c = vm.find_class(cls_path).unwrap();
                let _ = vm.find_method(c, "CheckGoToDyingState", None).unwrap();
            }
            (vm, dir)
        };

        let set_p = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
            let cls = vm.space.heap.get(o).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.write(o, PropAddr::scalar(p), v).unwrap();
        };
        let get_p = |vm: &Vm, o: ObjRef, name: &str| -> Value {
            let cls = vm.space.heap.get(o).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
        };
        let goto = |vm: &mut Vm, o: ObjRef, state_name: &str| {
            let f = vm.find_function("WillowGame.Object.GotoState").unwrap();
            let n = if state_name.is_empty() {
                ow_object::ids::NameId::NONE
            } else {
                vm.space.names.intern(state_name)
            };
            vm.call(f, Some(o), vec![Value::Name(n)]).unwrap();
        };

        // 2a: starting outside state `injured`, first dispatch transitions via GotoState('Dying'), second sees 'Dying'.
        let (mut vm, dir) = build_packaged_vm();
        let wi_cls = vm.find_class("WillowGame.WorldInfo").unwrap();
        let dd_cls = vm.find_class("WillowGame.BodyClassDeathDefinition").unwrap();
        let pp_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
        let ai_cls = vm.find_class("WillowGame.WillowAIPawn").unwrap();
        let world = vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
        set_p(&mut vm, world, "TimeSeconds", Value::Float(4.0));
        let death = vm.space.alloc(dd_cls, "Death", None, Origin::Runtime).unwrap();
        let maya = vm.space.alloc(pp_cls, "Maya", None, Origin::Runtime).unwrap();
        set_p(&mut vm, maya, "WorldInfo", Value::Object(Some(world)));
        set_p(&mut vm, maya, "MyDeathDef", Value::Object(Some(death)));
        set_p(&mut vm, maya, "bDidServerGibPawn", Value::Bool(true));

        let log_a: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let log_a1 = Rc::clone(&log_a);
        let base_fn = vm.find_function("WillowGame.WillowPawn.CheckGoToDyingState").unwrap();
        let dying_name = vm.space.names.intern("Dying");
        let goto_fn = vm.find_function("WillowGame.Object.GotoState").unwrap();
        vm.register_native_for(
            base_fn,
            Rc::new(move |c| {
                let me = c.this.unwrap();
                if c.vm.space.heap.get(me).unwrap().state != Some(dying_name) {
                    log_a1.borrow_mut().push("enter_dying");
                    c.vm.call(goto_fn, Some(me), vec![Value::Name(dying_name)])?;
                } else {
                    log_a1.borrow_mut().push("already_dying");
                }
                Ok(Value::None)
            }),
        )
        .unwrap();
        assert!(!try_full_body_gib(&mut vm, maya, 80.0, None, None, None).unwrap());
        assert_eq!(*log_a.borrow(), vec!["enter_dying", "already_dying"]);
        assert_eq!(get_p(&vm, maya, "bGibbed"), Value::Bool(false));

        // 2b & 2d: child state `SubInjured` (extends `injured`) resolves parent `injured.CheckGoToDyingState` via
        // `ow_vm::states::find_loaded_event` on BOTH WillowPlayerPawn (2x) and WillowAIPawn (1x).
        let log_b: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let log_b1 = Rc::clone(&log_b);
        let maya_b = vm.space.alloc(pp_cls, "MayaSubInjured", None, Origin::Runtime).unwrap();
        set_p(&mut vm, maya_b, "WorldInfo", Value::Object(Some(world)));
        set_p(&mut vm, maya_b, "MyDeathDef", Value::Object(Some(death)));
        set_p(&mut vm, maya_b, "bDidServerGibPawn", Value::Bool(true));
        goto(&mut vm, maya_b, "SubInjured");
        let inj_fn = vm
            .find_function("WillowGame.WillowPlayerPawn.injured.CheckGoToDyingState")
            .unwrap();
        vm.register_native_for(
            inj_fn,
            Rc::new(move |_| {
                log_b1.borrow_mut().push("player_injured");
                Ok(Value::None)
            }),
        )
        .unwrap();
        // Verify `find_loaded_method` alone would have missed the parent state, while `try_full_body_gib` finds it!
        let sub_name = vm.space.names.intern("SubInjured");
        assert_ne!(
            vm.find_loaded_method(pp_cls, "CheckGoToDyingState", Some(sub_name)),
            Some(Some(inj_fn)),
            "find_loaded_method alone skips parent state"
        );
        assert!(!try_full_body_gib(&mut vm, maya_b, 80.0, None, None, None).unwrap());
        assert_eq!(*log_b.borrow(), vec!["player_injured", "player_injured"]);
        assert_eq!(get_p(&vm, maya_b, "bGibbed"), Value::Bool(false));

        // 2c: clearing state (`GotoState('')`) during first dispatch makes second dispatch re-resolve to base method.
        let (mut vm_c, dir_c) = build_packaged_vm();
        let wi_cls_c = vm_c.find_class("WillowGame.WorldInfo").unwrap();
        let dd_cls_c = vm_c.find_class("WillowGame.BodyClassDeathDefinition").unwrap();
        let pp_cls_c = vm_c.find_class("WillowGame.WillowPlayerPawn").unwrap();
        let world_c = vm_c.space.alloc(wi_cls_c, "WIC", None, Origin::Runtime).unwrap();
        let death_c = vm_c.space.alloc(dd_cls_c, "DeathC", None, Origin::Runtime).unwrap();
        let maya_c = vm_c.space.alloc(pp_cls_c, "MayaC", None, Origin::Runtime).unwrap();
        set_p(&mut vm_c, maya_c, "WorldInfo", Value::Object(Some(world_c)));
        set_p(&mut vm_c, maya_c, "MyDeathDef", Value::Object(Some(death_c)));
        set_p(&mut vm_c, maya_c, "bDidServerGibPawn", Value::Bool(true));
        let goto_fn_c = vm_c.find_function("WillowGame.Object.GotoState").unwrap();
        let base_fn_c = vm_c.find_function("WillowGame.WillowPawn.CheckGoToDyingState").unwrap();
        let inj_fn_c = vm_c
            .find_function("WillowGame.WillowPlayerPawn.injured.CheckGoToDyingState")
            .unwrap();
        let log_c: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let log_c_inj = Rc::clone(&log_c);
        let log_c_base = Rc::clone(&log_c);
        vm_c.register_native_for(
            inj_fn_c,
            Rc::new(move |c| {
                log_c_inj.borrow_mut().push("injured_first");
                let me = c.this.unwrap();
                c.vm.call(goto_fn_c, Some(me), vec![Value::Name(ow_object::ids::NameId::NONE)])?;
                Ok(Value::None)
            }),
        )
        .unwrap();
        vm_c.register_native_for(
            base_fn_c,
            Rc::new(move |_| {
                log_c_base.borrow_mut().push("base_second");
                Ok(Value::None)
            }),
        )
        .unwrap();
        goto(&mut vm_c, maya_c, "injured");
        assert!(!try_full_body_gib(&mut vm_c, maya_c, 80.0, None, None, None).unwrap());
        assert_eq!(*log_c.borrow(), vec!["injured_first", "base_second"]);
        let _ = std::fs::remove_dir_all(&dir_c);

        // 2d (AI pawn in child state `SubInjured` extending `injured`): dispatches `WillowAIPawn.injured.CheckGoToDyingState`.
        let log_ai: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let log_ai1 = Rc::clone(&log_ai);
        let ai_p = vm.space.alloc(ai_cls, "AISubInjured", None, Origin::Runtime).unwrap();
        set_p(&mut vm, ai_p, "WorldInfo", Value::Object(Some(world)));
        set_p(&mut vm, ai_p, "MyDeathDef", Value::Object(Some(death)));
        set_p(&mut vm, ai_p, "bDidServerGibPawn", Value::Bool(true));
        goto(&mut vm, ai_p, "SubInjured");
        let ai_inj_fn = vm
            .find_function("WillowGame.WillowAIPawn.injured.CheckGoToDyingState")
            .unwrap();
        vm.register_native_for(
            ai_inj_fn,
            Rc::new(move |_| {
                log_ai1.borrow_mut().push("ai_injured");
                Ok(Value::None)
            }),
        )
        .unwrap();
        assert!(try_full_body_gib(&mut vm, ai_p, 80.0, None, None, None).unwrap());
        assert_eq!(*log_ai.borrow(), vec!["ai_injured"]);
        assert_eq!(get_p(&vm, ai_p, "bGibbed"), Value::Bool(true));

        // 2e (Sol r1 HIGH 1 — `marks` includes `class_code_loads()`): first CheckGoToDyingState loads an unloaded
        // packaged class's code (0 heap writes, 0 RNG draws, 0 DefStore loads), second returns NotYet -> must carry
        // "stopped after partial writes:".
        let (mut vm_cl, dir_cl) = build_packaged_vm();
        let wi_cls_cl = vm_cl.find_class("WillowGame.WorldInfo").unwrap();
        let dd_cls_cl = vm_cl.find_class("WillowGame.BodyClassDeathDefinition").unwrap();
        let pp_cls_cl = vm_cl.find_class("WillowGame.WillowPlayerPawn").unwrap();
        let world_cl = vm_cl.space.alloc(wi_cls_cl, "WICL", None, Origin::Runtime).unwrap();
        let death_cl = vm_cl.space.alloc(dd_cls_cl, "DeathCL", None, Origin::Runtime).unwrap();
        let maya_cl = vm_cl.space.alloc(pp_cls_cl, "MayaClassLoad", None, Origin::Runtime).unwrap();
        set_p(&mut vm_cl, maya_cl, "WorldInfo", Value::Object(Some(world_cl)));
        set_p(&mut vm_cl, maya_cl, "MyDeathDef", Value::Object(Some(death_cl)));
        set_p(&mut vm_cl, maya_cl, "bDidServerGibPawn", Value::Bool(true));
        let base_fn_cl = vm_cl.find_function("WillowGame.WillowPawn.CheckGoToDyingState").unwrap();
        let cl_calls = Rc::new(std::cell::Cell::new(0u32));
        let cl_calls_in = Rc::clone(&cl_calls);
        vm_cl
            .register_native_for(
                base_fn_cl,
                Rc::new(move |c| {
                    let n = cl_calls_in.get() + 1;
                    cl_calls_in.set(n);
                    if n == 1 {
                        let writes_before = c.vm.space.heap.committed_writes();
                        let draws_before = c.vm.rng.draws();
                        let defs_before = c.vm.defs.load_transitions();
                        let loads_before = c.vm.class_code_loads();
                        let extra_cls = c.vm.find_class("WillowGame.ExtraLazyClass")?;
                        let _ = c.vm.find_method(extra_cls, "Ping", None)?;
                        assert!(c.vm.class_code_loads() > loads_before, "callback loaded class code");
                        assert_eq!(c.vm.space.heap.committed_writes(), writes_before, "0 heap writes");
                        assert_eq!(c.vm.rng.draws(), draws_before, "0 RNG draws");
                        assert_eq!(c.vm.defs.load_transitions(), defs_before, "0 DefStore loads");
                        Ok(Value::None)
                    } else {
                        Err(NotYet::not_ported("second dispatch after class code load", RECORD_TRY_GIB).into())
                    }
                }),
            )
            .unwrap();
        let err_cl = try_full_body_gib(&mut vm_cl, maya_cl, 80.0, None, None, None).unwrap_err();
        match err_cl {
            VmError::NotYet(n) => {
                assert_eq!(n.missing, Missing::NotPorted);
                assert!(
                    n.what.starts_with("stopped after partial writes:"),
                    "class_code_loads() must mark second NotYet as after_partial_writes: {n}"
                );
            }
            other => panic!("expected NotYet after class_code_loads(), got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir_cl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Direct Reference-mode call to `try_full_body_gib` (Sol r1 LOW 5) refuses with NotPorted and zero writes.
    {
        let mut xr = fx_in(ParityMode::Reference);
        let ai_r = xr.make("WillowGame.WillowAIPawn");
        let before = xr.marks();
        let err = try_full_body_gib(&mut xr.vm, ai_r, 10.0, None, None, None).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
        assert_eq!(xr.marks(), before);
    }

    // Post-write NotYet inside second CheckGoToDyingState (after first mutates) carries "stopped after partial writes:".
    let mut x2 = fx();
    let world2 = x2.make("Engine.WorldInfo");
    x2.set(world2, "TimeSeconds", Value::Float(4.0));
    let maya2 = x2.make("WillowGame.WillowPlayerPawn");
    let death2 = x2.make("WillowGame.BodyClassDeathDefinition");
    x2.set(maya2, "WorldInfo", Value::Object(Some(world2)));
    x2.set(maya2, "MyDeathDef", Value::Object(Some(death2)));
    x2.set(maya2, "bDidServerGibPawn", Value::Bool(true));
    let willow_cls2 = x2.class("WillowGame.WillowPawn");
    let p_death_time = x2.vm.space.prop(willow_cls2, "DeathTime").unwrap();
    let check_fn2 = x2
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(willow_cls2),
        )
        .unwrap();
    x2.vm.declare_method(willow_cls2, "CheckGoToDyingState", None, check_fn2).unwrap();
    let count2 = Rc::new(std::cell::Cell::new(0u32));
    let count2_c = Rc::clone(&count2);
    x2.vm.register_native(
        "WillowPawn.CheckGoToDyingState()",
        Rc::new(move |c| {
            let n = count2_c.get() + 1;
            count2_c.set(n);
            if n == 1 {
                c.vm.space.write(maya2, PropAddr::scalar(p_death_time), Value::Float(9.0))?;
                Ok(Value::None)
            } else {
                Err(NotYet::not_ported("synthetic after write in second dispatch", RECORD_TRY_GIB).into())
            }
        }),
    )
    .unwrap();
    let err = try_full_body_gib(&mut x2.vm, maya2, 80.0, None, None, None).unwrap_err();
    assert!(err.to_string().contains("stopped after partial writes:"), "{err}");
    assert_eq!(count2.get(), 2);

    // Reference mode leaves TryFullBodyGib unbound; Off hit::Pack binds it with zero shadows.
    let mut r = fx_in(ParityMode::Reference);
    let w_cls_r = r.class("WillowGame.WillowPawn");
    let fn_gib_r = r
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse(TRY_FULL_BODY_GIB).unwrap(),
                "WillowPawn.TryFullBodyGib(test)",
            )
            .with_owner(w_cls_r),
        )
        .unwrap();
    crate::hit::Pack.register(&mut r.vm).unwrap();
    assert!(!r.vm.is_bound(fn_gib_r), "Reference must leave TryFullBodyGib unbound");

    audit_new_vms(true);
    let mut off = fx_in(ParityMode::Off);
    audit_new_vms(false);
    let w_cls_o = off.class("WillowGame.WillowPawn");
    let fn_gib_o = off
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse(TRY_FULL_BODY_GIB).unwrap(),
                "WillowPawn.TryFullBodyGib(test)",
            )
            .with_owner(w_cls_o),
        )
        .unwrap();
    crate::hit::Pack.register(&mut off.vm).unwrap();
    assert!(off.vm.is_bound_unaudited(fn_gib_o), "Off binds TryFullBodyGib");
    assert!(off.vm.native_shadows().is_empty(), "zero shadows: {:?}", off.vm.native_shadows());
}

/// Test 4: `GetParent`.
#[test]
fn get_parent_s_cases() {
    let mut x = fx();
    let pawn = x.make("WillowGame.WillowPawn");
    assert_eq!(get_parent(&x.vm, pawn).unwrap(), None);
    let owner = x.make("WillowGame.WillowPawn");
    x.set(pawn, "Owner", Value::Object(Some(owner)));
    assert_eq!(get_parent(&x.vm, pawn).unwrap(), Some(owner), "a WillowPawn owner");
    let thing = x.make("Engine.Actor");
    x.set(pawn, "Owner", Value::Object(Some(thing)));
    assert_eq!(get_parent(&x.vm, pawn).unwrap(), None, "a non-pawn owner");
    let ai = x.make("WillowGame.WillowAIPawn");
    let parent = x.make("WillowGame.WillowPawn");
    x.set(ai, "SpawnParent", Value::Object(Some(parent)));
    assert_eq!(get_parent(&x.vm, ai).unwrap(), Some(parent), "SpawnParent");
    x.set(ai, "SpawnParent", Value::Object(None));
    let body = x.make("WillowGame.BodyClassDefinition");
    x.set(body, "bOnlyDisplayParentInfoWhileAttached", Value::Bool(true));
    x.set(ai, "BodyClass", Value::Object(Some(body)));
    let base = x.make("WillowGame.WillowPawn");
    x.set(ai, "Base", Value::Object(Some(base)));
    assert_eq!(get_parent(&x.vm, ai).unwrap(), Some(base), "the body flag with a pawn Base");
    let car = x.make("Engine.Pawn");
    x.set(pawn, "DrivenVehicle", Value::Object(Some(car)));
    assert_eq!(not_read(get_parent(&x.vm, pawn).unwrap_err()), PARENT_VEHICLE);
}

/// Test 5: the shield getters: an invalid reference, the two plain fields as floats; a valid pool, its values.
#[test]
fn the_shield_getters_read_the_pool_or_the_plain_fields() {
    let mut x = fx();
    let pawn = x.make("WillowGame.WillowPawn");
    x.set(pawn, "ShieldVar", Value::Int(7));
    x.set(pawn, "ShieldMaxVar", Value::Int(40));
    assert_eq!(shield(&x.vm, pawn).unwrap(), (7.0, 40.0));
    let manager = x.make("Engine.ResourcePoolManager");
    let pool = x.make("Engine.ResourcePool");
    x.set(pool, "PoolGUID", Value::Byte(3));
    x.set(pool, "CurrentValue", Value::Float(12.0));
    x.set(pool, "MaxValue", Value::Float(90.0));
    x.set(manager, "ResourcePools", Value::Object(Some(pool)));
    let r = ow_world::pools::PoolRef::new(Some(manager), 0, 3, None);
    let v = ow_world::pools::ref_value(&x.vm.space, x.reference, r).unwrap();
    x.set(pawn, "ShieldArmor", v);
    let before = x.marks();
    assert_eq!(shield(&x.vm, pawn).unwrap(), (12.0, 90.0));
    assert_eq!(x.marks(), before, "write-free");
    // Review of #804, item 2: a manager the store has not loaded is the NotRead, before the resolve reads it.
    x.vm.space.heap.get_mut(manager).unwrap().slots.clear();
    let text = not_read(shield(&x.vm, pawn).unwrap_err());
    assert!(text.contains("ResourcePoolManager") && text.contains("not loaded"), "{text}");
}

/// Test 6: `ShakeView` copies the struct and sets the three lengths; another receiver is the `NotRead`.
#[test]
fn shake_view_copies_the_info() {
    let mut x = fx();
    let pc = x.make("WillowGame.WillowPlayerController");
    let info = Value::structure(x.shake, vec![Value::Float(0.25), Value::Float(0.5), Value::Float(0.75)]);
    shake_view(&mut x.vm, pc, &info).unwrap();
    assert_eq!(x.get(pc, "CurrentViewShake"), info);
    assert_eq!(x.get(pc, "ShakeOffsetLength"), Value::Float(0.25));
    assert_eq!(x.get(pc, "ShakeRotLength"), Value::Float(0.5));
    assert_eq!(x.get(pc, "ShakeFOVLength"), Value::Float(0.75));
    let plain = x.make("Engine.PlayerController");
    assert_eq!(not_read(shake_view(&mut x.vm, plain, &info).unwrap_err()), SHAKE_OTHER);
}

/// Test 7: `DoForceFeedbackWaveform`'s gates; with a manager the `NotRead`, nothing written.
#[test]
fn force_feedback_s_gates() {
    let mut x = fx();
    let pc = x.make("Engine.PlayerController");
    let input = x.make("Engine.PlayerInput");
    x.set(pc, "PlayerInput", Value::Object(Some(input)));
    let manager = x.make("Core.Object");
    let info = x.make("Core.Object");
    x.set(pc, "ForceFeedbackManager", Value::Object(Some(manager)));
    x.set(pc, "PlayerReplicationInfo", Value::Object(Some(info)));
    let before = x.marks();
    force_feedback(&x.vm, pc, None).unwrap();
    assert_eq!(x.marks(), before, "no gamepad: nothing");
    x.set(input, "bUsingGamepad", Value::Bool(true));
    x.set(pc, "ForceFeedbackManager", Value::Object(None));
    force_feedback(&x.vm, pc, None).unwrap();
    x.set(pc, "ForceFeedbackManager", Value::Object(Some(manager)));
    x.set(pc, "PlayerReplicationInfo", Value::Object(None));
    force_feedback(&x.vm, pc, None).unwrap();
    x.set(pc, "PlayerReplicationInfo", Value::Object(Some(info)));
    let waveform = x.make("Test.ToyWaveform");
    let before = x.marks();
    assert_eq!(not_read(force_feedback(&x.vm, pc, Some(waveform)).unwrap_err()), FEEDBACK_PLAY);
    assert_eq!(x.marks(), before, "nothing written: decided before the Scale write");
    assert_eq!(x.get(waveform, "Scale"), Value::Float(0.0));
    let bare = x.make("Core.Object");
    assert!(matches!(force_feedback(&x.vm, pc, Some(bare)), Err(VmError::Script { .. })), "a waveform with no Scale");
    // NATIVE_LINKS_3_4_TAIL.md section 9, row 6 (test 6): a waveform not built (a stand-in short of its slots) answers
    // nothing with no gamepad, nothing loaded; past the gates its residency refuses first.
    let class = x.vm.space.classes.by_path("Test.ToyWaveform").unwrap();
    let lazy = x.vm.space.alloc_stand_in(class, "Lazy", ow_object::heap::Origin::Default { class }).unwrap();
    x.set(input, "bUsingGamepad", Value::Bool(false));
    let before = x.marks();
    force_feedback(&x.vm, pc, Some(lazy)).unwrap();
    assert_eq!(x.marks(), before, "no gamepad: nothing, nothing loaded");
    x.set(input, "bUsingGamepad", Value::Bool(true));
    let what = not_read(force_feedback(&x.vm, pc, Some(lazy)).unwrap_err());
    assert_ne!(what, FEEDBACK_PLAY, "the residency check comes first: {what}");
}

/// Test 8: `GetCombatMusicManager`.
#[test]
fn combat_music_manager_s_cases() {
    let mut x = fx();
    let game = x.make("WillowGame.WillowGameInfo");
    let before = x.marks();
    assert_eq!(not_read(combat_music_manager(&x.vm, game).unwrap_err()), MUSIC_LAZY);
    assert_eq!(x.marks(), before);
    let manager = x.make("Core.Object");
    x.set(game, "GlobalCombatMusicManager", Value::Object(Some(manager)));
    assert_eq!(combat_music_manager(&x.vm, game).unwrap(), manager);
}

/// Test 9: the declarations: a receiver whose class lacks the read fields is a data error.
#[test]
fn undeclared_fields_are_script_errors() {
    let mut x = fx();
    let thing = x.make("Engine.Actor");
    assert!(matches!(try_full_body_gib(&mut x.vm, thing, 10.0, None, None, None), Err(VmError::Script { .. })));
    assert!(matches!(shield(&x.vm, thing), Err(VmError::Script { .. })));
    assert!(matches!(force_feedback(&x.vm, thing, None), Err(VmError::Script { .. })));
    assert!(matches!(combat_music_manager(&x.vm, thing), Err(VmError::Script { .. })));
}

/// Regression: mistyped or fixed-array `Pairs` / `NumFreeIndices` fields in `TargetableAllegianceMap` must refuse
/// with `VmError::Script` (write-free) rather than silently falling through to empty.
#[test]
fn try_full_body_gib_rejects_malformed_targetable_allegiance_map_fields() {
    let mut x = fx();
    let obj_cls = x.class("Core.Object");
    let willow_cls = x.class("WillowGame.WillowPawn");
    let fn_id = x
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(willow_cls),
        )
        .unwrap();
    x.vm.declare_method(willow_cls, "CheckGoToDyingState", None, fn_id).unwrap();
    x.vm.register_native("WillowPawn.CheckGoToDyingState()", Rc::new(|_| Ok(Value::None)))
        .unwrap();

    let world = x.make("Engine.WorldInfo");
    let death = x.make("WillowGame.BodyClassDeathDefinition");
    let ai = x.make("WillowGame.WillowAIPawn");
    x.set(ai, "WorldInfo", Value::Object(Some(world)));
    x.set(ai, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai, "bDidServerGibPawn", Value::Bool(true));

    // Case 1: Pairs declared as Int (value 0 -> all-zero struct must still fail with VmError::Script, not empty).
    let bad_pairs_sid = x
        .vm
        .space
        .classes
        .define_struct(
            "Test.BadPairsMap",
            None,
            vec![PropertyDecl::new(x.vm.space.names.intern("Pairs"), PropKind::Int)],
        )
        .unwrap();
    let tl1_cls = x
        .vm
        .space
        .classes
        .define(
            "Test.BadPairsTargetableList",
            Some(obj_cls),
            vec![
                PropertyDecl::new(
                    x.vm.space.names.intern("FullTargetableList"),
                    PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
                ),
                PropertyDecl::new(x.vm.space.names.intern("TargetableAllegianceMap"), PropKind::Struct(bad_pairs_sid)),
            ],
        )
        .unwrap();
    let tl1 = x.vm.space.alloc(tl1_cls, "TL1", None, Origin::Runtime).unwrap();
    let globals = x.make("Engine.GearboxEngineGlobals");
    x.set(globals, "TheTargetableList", Value::Object(Some(tl1)));
    let wq = x.vm.add_service(ow_world::query::WorldQuery::default()).unwrap();
    wq.borrow_mut().set_globals(globals);

    let before = x.marks();
    let err = try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("Pairs")),
        "expected Script error mentioning Pairs, got {err}"
    );
    assert_eq!(x.marks(), before);

    // Case 2: NumFreeIndices declared with array_dim == 2 must fail with VmError::Script, not default to 0.
    let bad_free_sid = x
        .vm
        .space
        .classes
        .define_struct(
            "Test.BadFreeSparse",
            None,
            vec![
                PropertyDecl::new(
                    x.vm.space.names.intern("Elements"),
                    PropKind::Array(Box::new(PropKind::Int)),
                ),
                PropertyDecl::new(x.vm.space.names.intern("NumFreeIndices"), PropKind::Int).with_array_dim(2),
            ],
        )
        .unwrap();
    let tl2_cls = x
        .vm
        .space
        .classes
        .define(
            "Test.BadFreeTargetableList",
            Some(obj_cls),
            vec![
                PropertyDecl::new(
                    x.vm.space.names.intern("FullTargetableList"),
                    PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
                ),
                PropertyDecl::new(x.vm.space.names.intern("TargetableAllegianceMap"), PropKind::Struct(bad_free_sid)),
            ],
        )
        .unwrap();
    let tl2 = x.vm.space.alloc(tl2_cls, "TL2", None, Origin::Runtime).unwrap();
    x.set(globals, "TheTargetableList", Value::Object(Some(tl2)));

    let before = x.marks();
    let err = try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("NumFreeIndices")),
        "expected Script error mentioning NumFreeIndices, got {err}"
    );
    assert_eq!(x.marks(), before);
}

/// Regression: an uncallable (unbound native or missing-bytecode) `CheckGoToDyingState` must fail in preflight
/// via `Vm::check_call` BEFORE any gibbing writes (`bGibbed`, `bHidden`, `bDidServerGibPawn`, `bNetDirty`).
#[test]
fn try_full_body_gib_check_call_refuses_uncallable_check_go_to_dying_state_write_free() {
    for unbound_native in [true, false] {
        let mut x = fx();
        let willow_cls = x.class("WillowGame.WillowPawn");
        let path = ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap();
        let decl = if unbound_native {
            FunctionDecl::native(path, "WillowPawn.CheckGoToDyingState()").with_owner(willow_cls)
        } else {
            FunctionDecl::script(path).with_owner(willow_cls)
        };
        let fn_id = x.vm.declare_function(decl).unwrap();
        x.vm.declare_method(willow_cls, "CheckGoToDyingState", None, fn_id).unwrap();

        let world = x.make("Engine.WorldInfo");
        let death = x.make("WillowGame.BodyClassDeathDefinition");
        let ai = x.make("WillowGame.WillowAIPawn");
        x.set(ai, "WorldInfo", Value::Object(Some(world)));
        x.set(ai, "MyDeathDef", Value::Object(Some(death)));
        x.set(ai, "bDidServerGibPawn", Value::Bool(true));

        let before = x.marks();
        let err = try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(_) | VmError::Script { .. }),
            "expected call-entry refusal (unbound_native={unbound_native}), got {err}"
        );
        assert_eq!(x.marks(), before, "zero heap writes on check_call refusal (unbound_native={unbound_native})");
        assert_eq!(x.get(ai, "bGibbed"), Value::Bool(false));
        assert_eq!(x.get(ai, "bHidden"), Value::Bool(false));
        assert_eq!(x.get(ai, "bNetDirty"), Value::Bool(false));
    }
}

/// Regression (Sol r1 MED 4): when the pawn's class declares `WorldInfo` and the value is explicitly `None`,
/// `gib_world_info_opt` must NOT fall back to `CombatState.world`: local eligibility refuses with `LayerAbsent` and
/// forced gib (`bDidServerGibPawn == true`) skips off-client replication flags.
#[test]
fn try_full_body_gib_world_info_explicit_none_does_not_fall_back_to_combat_state() {
    let mut x = fx();
    let willow_cls = x.class("WillowGame.WillowPawn");
    let fn_id = x
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(willow_cls),
        )
        .unwrap();
    x.vm.declare_method(willow_cls, "CheckGoToDyingState", None, fn_id).unwrap();
    x.vm.register_native("WillowPawn.CheckGoToDyingState()", Rc::new(|_| Ok(Value::None)))
        .unwrap();

    let world = x.make("Engine.WorldInfo");
    x.set(world, "TimeSeconds", Value::Float(4.0));
    x.set(world, "NetMode", Value::Byte(0));
    let st = x.vm.add_service(crate::hit::CombatState::default()).unwrap();
    st.borrow_mut().world = Some(world);

    let death = x.make("WillowGame.BodyClassDeathDefinition");
    x.set(
        death,
        "GibTriggers",
        Value::Array(Rc::new(vec![Value::Struct(Rc::new(StructValue {
            ty: x.gore_trigger,
            fields: vec![Value::Float(0.5), Value::Object(None), Value::Class(None)],
        }))])),
    );

    // 1. Local eligibility (`bDidServerGibPawn == false`) with `Pawn.WorldInfo == None` refuses `LayerAbsent` write-free.
    let ai_local = x.make("WillowGame.WillowAIPawn");
    x.set(ai_local, "WorldInfo", Value::Object(None));
    x.set(ai_local, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai_local, "HealthVar", Value::Float(0.0));
    x.set(ai_local, "HealthMaxVar", Value::Float(100.0));
    x.set(ai_local, "DeathTime", Value::Float(4.0));
    let before = x.marks();
    let err = try_full_body_gib(&mut x.vm, ai_local, 80.0, None, None, None).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
        "expected LayerAbsent when Pawn.WorldInfo is explicitly None, got {err:?}"
    );
    assert_eq!(x.marks(), before);

    // 2. Forced gib (`bDidServerGibPawn == true`) with `Pawn.WorldInfo == None` skips off-client replication flags.
    let ai_forced = x.make("WillowGame.WillowAIPawn");
    x.set(ai_forced, "WorldInfo", Value::Object(None));
    x.set(ai_forced, "MyDeathDef", Value::Object(Some(death)));
    x.set(ai_forced, "bDidServerGibPawn", Value::Bool(true));
    assert!(try_full_body_gib(&mut x.vm, ai_forced, 10.0, None, None, None).unwrap());
    assert_eq!(x.get(ai_forced, "bGibbed"), Value::Bool(true));
    assert_eq!(x.get(ai_forced, "bHidden"), Value::Bool(true));
    assert_eq!(
        x.get(ai_forced, "bSkipHiddenReplication"),
        Value::Bool(false),
        "must not set off-client replication flags from CombatState.world when Pawn.WorldInfo is explicitly None"
    );
}

/// Regression (Sol r1 MED 2): when `MyDeathDef.BehaviorProviderDefinition` is `Some(...)` and no behavior dispatch
/// hook is installed (`CombatState` absent or `on_behavior_event == None`), `try_full_body_gib` must refuse in
/// preflight with `LayerAbsent` and zero writes rather than silently skipping `OnDeathGib`.
#[test]
fn try_full_body_gib_refuses_bpd_without_behavior_hook_write_free() {
    for install_combat_state in [false, true] {
        let mut x = fx();
        let willow_cls = x.class("WillowGame.WillowPawn");
        let fn_id = x
            .vm
            .declare_function(
                FunctionDecl::native(
                    ow_core::ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                    "WillowPawn.CheckGoToDyingState()",
                )
                .with_owner(willow_cls),
            )
            .unwrap();
        x.vm.declare_method(willow_cls, "CheckGoToDyingState", None, fn_id).unwrap();
        x.vm.register_native("WillowPawn.CheckGoToDyingState()", Rc::new(|_| Ok(Value::None)))
            .unwrap();
        if install_combat_state {
            let _ = x.vm.add_service(crate::hit::CombatState::default()).unwrap();
        }
        let world = x.make("Engine.WorldInfo");
        let bpd = x.make("Core.Object");
        let death = x.make("WillowGame.BodyClassDeathDefinition");
        x.set(death, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
        let ai = x.make("WillowGame.WillowAIPawn");
        x.set(ai, "WorldInfo", Value::Object(Some(world)));
        x.set(ai, "MyDeathDef", Value::Object(Some(death)));
        x.set(ai, "bDidServerGibPawn", Value::Bool(true));

        let before = x.marks();
        let err = try_full_body_gib(&mut x.vm, ai, 10.0, None, None, None).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
            "install_combat_state={install_combat_state}: expected LayerAbsent, got {err:?}"
        );
        assert_eq!(x.marks(), before);
        assert_eq!(x.get(ai, "bGibbed"), Value::Bool(false));
    }
}
