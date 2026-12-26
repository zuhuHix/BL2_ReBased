//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Wave 14 #6 E2E & unit tests for `ow-world` (`actors.rs`):
//! - First-hour UE3 actor walk variants (`ChildActors`, `BasedActors`, `TouchingActors`, `RadiusActors`,
//!   `CollidingActors`, `OverlappingActors`, `VisibleActors`, `VisibleCollidingActors`): deterministic ordering,
//!   destroyed/hidden/collision/class filters, line-of-sight via `WorldCollisionProvider`, and NaN/Inf/zero/negative
//!   radius/extent guards.
//! - Template sub-object property & component propagation in `ParityMode::Off` (with `WorldCollisionProvider`
//!   honoring the template's custom `CollisionComponent` dimensions) vs strict `NotYet { NotRead }` refusal in
//!   `ParityMode::Reference`.
//! - Collision-gated `Spawn` / `BeginPlay` in `ParityMode::Off` when `WorldCollisionProvider` is installed:
//!   spot search (clear, deterministic nudge, fully blocked, non-finite location), post-`PreBeginPlay` world and
//!   actor-cylinder encroachment teardown (and `bNoCollisionFail` bypass), and post-`SetInitialState` floor-snap
//!   base search.
//! - Strict `ParityMode::Reference` preservation: all 8 new actor walk iterators remain unbound,
//!   `WorldCollisionProvider` is ignored, and Reference spawn refusals stay identical.
//!
//! Synthetic fixtures only (AGENTS.md rule 9). All Off-mode host rules exercised here are **UNVERIFIED** in game.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, ints};
use ow_vm::api::{FunctionDecl, IteratorResult, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_vm::natives_core;
use ow_world::actors::{
    BASED_ACTORS_KEY, CHILD_ACTORS_KEY, COLLIDING_ACTORS_KEY, OVERLAPPING_ACTORS_KEY,
    RADIUS_ACTORS_KEY, ROLE_AUTHORITY, SpawnRequest, SpawnTracked, TOUCHING_ACTORS_KEY,
    VISIBLE_ACTORS_KEY, VISIBLE_COLLIDING_ACTORS_KEY, destroy, spawn, spawn_tracking_inserted,
};
use ow_world::world::physics::{
    CapsuleSweepHit, FloorTraceHit, WorldCollisionProvider, install_world_collision_provider,
    world_collision_provider,
};
use ow_world::world::{BalanceState, World};

fn default_balance() -> BalanceSnapshot {
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .expect("valid balance snapshot")
}

/// Synthetic `Engine.upk` with `Core.Component` (via `Component`), `CylinderComponent`, `Actor`,
/// `WorldInfo`, `Probe`, `SpecialProbe`, and `TraceHitInfo` using invented values only.
fn build_synthetic_actor_walk_package() -> (Vec<u8>, Vec<u8>) {
    // Core.upk: Object, Vector, Rotator, Component
    let mut core = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "StrProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
        "ClassProperty",
    ]);
    let object = core.class("Object", 0);
    let vector = toy_struct(&mut core, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        core.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut core, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        core.prop("Int", rotator, f, 0, 0);
    }
    let component = core.class("Component", object);
    core.prop("Object", component, "Owner", 0, object);
    core.prop("Object", component, "Scene", 0, object);
    for b in [
        "bAttached",
        "bNeedsReattach",
        "bNeedsUpdateTransform",
        "bSkipChildComponentUpdate",
    ] {
        core.prop("Bool", component, b, 0, 0);
    }
    core.prop("Int", component, "CustomTag", 0, 0);

    // Engine.upk: CylinderComponent, Actor, WorldInfo, Probe, SpecialProbe
    let mut eng = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "StrProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
        "ClassProperty",
    ]);
    let core_pkg = eng.p.add_import("Core", "Package", 0, "Core");
    let imp_object = eng.p.add_import("Core", "Class", core_pkg, "Object");
    let imp_vector = eng.p.add_import("Core", "ScriptStruct", imp_object, "Vector");
    let imp_rotator = eng.p.add_import("Core", "ScriptStruct", imp_object, "Rotator");
    let imp_component = eng.p.add_import("Core", "Class", core_pkg, "Component");

    let cyl = eng.class("CylinderComponent", imp_component);
    eng.prop("Float", cyl, "CollisionRadius", 0, 0);
    eng.prop("Float", cyl, "CollisionHeight", 0, 0);

    let actor = eng.class("Actor", imp_object);
    let mut phys_payload = ints(&[0]);
    phys_payload.extend_from_slice(&eng.none);
    let phys_values = ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating"];
    phys_payload.extend(ints(&[0, phys_values.len() as i32]));
    for v in phys_values {
        let b = eng.p.fname(v, 0);
        phys_payload.extend_from_slice(&b);
    }
    let mut phys_exp = Export::new(eng.import("Enum"), "EPhysics", phys_payload);
    phys_exp.outer = actor;
    let physics_enum = eng.p.add_export_with(phys_exp);

    for b in [
        "bStatic",
        "bNoDelete",
        "bDeleteMe",
        "bPendingDelete",
        "bCollideWorld",
        "bCollideWhenPlacing",
        "bCollideActors",
        "bBlockActors",
        "bNetTemporary",
        "bShouldBaseAtStartup",
        "bHidden",
        "bTickIsDisabled",
    ] {
        eng.prop("Bool", actor, b, 0, 0);
    }
    eng.prop("Object", actor, "CollisionComponent", 0, imp_object);
    for b in ["Role", "RemoteRole", "TickGroup"] {
        eng.prop("Byte", actor, b, 0, 0);
    }
    eng.prop("Byte", actor, "Physics", 0, physics_enum);
    for f in ["LifeSpan", "CreationTime"] {
        eng.prop("Float", actor, f, 0, 0);
    }
    for o in ["Owner", "Base", "Instigator", "WorldInfo"] {
        eng.prop("Object", actor, o, 0, actor);
    }
    eng.prop("Struct", actor, "Location", 0, imp_vector);
    eng.prop("Struct", actor, "Rotation", 0, imp_rotator);
    for a in ["Attached", "Touching", "GeneratedEvents", "Components", "AllComponents"] {
        toy_array_of(&mut eng, actor, a, "Object", imp_object);
    }

    let wi = eng.class("WorldInfo", actor);
    eng.prop("Byte", wi, "NetMode", 0, 0);
    for f in ["TimeSeconds", "RealTimeSeconds", "TimeDilation", "DeltaSeconds"] {
        eng.prop("Float", wi, f, 0, 0);
    }
    eng.prop("Bool", wi, "bBegunPlay", 0, 0);

    let probe = eng.class("Probe", actor);
    eng.prop("Int", probe, "Payload", 0, 0);

    let _special = eng.class("SpecialProbe", probe);

    (core.p.build(), eng.p.build())
}

static NEXT_TMP_DIR: AtomicU32 = AtomicU32::new(1);

struct Fixture {
    tmp_dir: PathBuf,
    w: World,
    wi: ObjRef,
    probe: ClassId,
    special: ClassId,
    cyl: ClassId,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

fn new_fixture(parity: ParityMode, begin_play: bool) -> Fixture {
    let tmp_dir = std::env::temp_dir().join(format!(
        "ow-world-w14-actors-{}-{}",
        std::process::id(),
        NEXT_TMP_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&tmp_dir).expect("create synthetic temp dir");
    let (core_bytes, eng_bytes) = build_synthetic_actor_walk_package();
    std::fs::write(tmp_dir.join("Core.upk"), core_bytes).expect("write Core.upk");
    std::fs::write(tmp_dir.join("Engine.upk"), eng_bytes).expect("write Engine.upk");

    let defs = DefStore::open(tmp_dir.clone(), IdentityPolicy::FirstInScanOrder, parity)
        .expect("open synthetic DefStore");
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        parity,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    natives_core::register(&mut vm).expect("register core natives");
    let mut w = World::new(vm, BalanceState::new(default_balance()), &[]).expect("World::new");
    let wi_class = w.vm.find_class("Engine.WorldInfo").expect("WorldInfo");
    let wi = w.vm.instantiate(wi_class, "WorldInfo_0").expect("instantiate WorldInfo");
    set_prop(&mut w.vm, wi, "TimeDilation", Value::Float(1.0));
    set_prop(&mut w.vm, wi, "TimeSeconds", Value::Float(5.0));
    set_prop(&mut w.vm, wi, "Role", Value::Byte(ROLE_AUTHORITY));
    w.actors().borrow_mut().place_world_info(wi).expect("place_world_info");
    if begin_play {
        w.actors().borrow_mut().begin_play();
    }
    let probe = w.vm.find_class("Engine.Probe").expect("Probe");
    let special = w.vm.find_class("Engine.SpecialProbe").expect("SpecialProbe");
    let cyl = w.vm.find_class("Engine.CylinderComponent").expect("CylinderComponent");
    Fixture { tmp_dir, w, wi, probe, special, cyl }
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).expect("live object").class;
    let p = vm.space.prop(class, name).expect("property");
    vm.space.write(o, PropAddr::scalar(p), v).expect("write property");
}

fn get_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).expect("live object").class;
    let p = vm.space.prop(class, name).expect("property");
    vm.space.read(o, PropAddr::scalar(p)).expect("read property").clone()
}

fn make_vec(vm: &Vm, xyz: [f32; 3]) -> Value {
    let sid = vm.space.classes.struct_by_path("Core.Object.Vector").expect("Vector struct");
    let layout = vm.space.classes.struct_layout(sid).expect("Vector layout");
    let mut fields = vec![Value::Float(0.0); layout.fields().count()];
    for (name, val) in [("X", xyz[0]), ("Y", xyz[1]), ("Z", xyz[2])] {
        let nid = vm.space.names.find(name).expect("axis name");
        let (idx, _) = layout.field(nid).expect("axis field");
        fields[idx as usize] = Value::Float(val);
    }
    Value::Struct(std::rc::Rc::new(StructValue { ty: sid, fields }))
}

fn read_vec(vm: &Vm, v: &Value) -> [f32; 3] {
    let Value::Struct(sv) = v else {
        panic!("expected Vector struct, got {v:?}");
    };
    let layout = vm.space.classes.struct_layout(sv.ty).expect("Vector layout");
    let get = |name: &str| -> f32 {
        let nid = vm.space.names.find(name).expect("axis");
        let (idx, _) = layout.field(nid).expect("field");
        match sv.fields[idx as usize] {
            Value::Float(f) => f,
            ref other => panic!("expected float for {name}, got {other:?}"),
        }
    };
    [get("X"), get("Y"), get("Z")]
}

fn attach_cylinder(vm: &mut Vm, owner: ObjRef, cyl_class: ClassId, name: &str, radius: f32, half_height: f32) -> ObjRef {
    let comp = vm
        .space
        .alloc(cyl_class, name, Some(owner), Origin::Runtime)
        .expect("alloc cylinder");
    set_prop(vm, comp, "CollisionRadius", Value::Float(radius));
    set_prop(vm, comp, "CollisionHeight", Value::Float(half_height));
    set_prop(vm, owner, "CollisionComponent", Value::Object(Some(comp)));
    comp
}

/// Synthetic 3D collision provider for testing LOS walls, blocked spawn volumes, and floor snapping.
struct SyntheticWorldCollision {
    /// Axis-aligned wall box `(min, max)` that blocks capsule sweeps and encroachments.
    blocked_box: Option<([f32; 3], [f32; 3])>,
    /// Optional walkable floor plane Z.
    floor_z: Option<f32>,
    /// Whether the floor is walkable.
    floor_walkable: bool,
}

impl WorldCollisionProvider for SyntheticWorldCollision {
    fn sweep_capsule(&self, start: [f32; 3], delta: [f32; 3], radius: f32, half_height: f32) -> CapsuleSweepHit {
        if let Some((bmin, bmax)) = self.blocked_box {
            // Simple segment-vs-expanded-AABB slab check across 32 samples.
            let exp_min = [bmin[0] - radius, bmin[1] - radius, bmin[2] - half_height];
            let exp_max = [bmax[0] + radius, bmax[1] + radius, bmax[2] + half_height];
            for i in 0..=32 {
                let t = i as f32 / 32.0;
                let p = [start[0] + delta[0] * t, start[1] + delta[1] * t, start[2] + delta[2] * t];
                if (0..3).all(|k| p[k] >= exp_min[k] && p[k] <= exp_max[k]) {
                    return CapsuleSweepHit {
                        fraction: t,
                        end: p,
                        normal: [-1.0, 0.0, 0.0],
                        hit: true,
                        start_penetrating: i == 0,
                    };
                }
            }
        }
        CapsuleSweepHit {
            fraction: 1.0,
            end: [start[0] + delta[0], start[1] + delta[1], start[2] + delta[2]],
            normal: [0.0, 0.0, 0.0],
            hit: false,
            start_penetrating: false,
        }
    }

    fn find_floor(&self, origin: [f32; 3], _radius: f32, half_height: f32, max_drop: f32) -> Option<FloorTraceHit> {
        let fz = self.floor_z?;
        let feet_z = origin[2] - half_height;
        if feet_z >= fz && (feet_z - fz) <= max_drop {
            Some(FloorTraceHit {
                floor_z: fz,
                normal: [0.0, 0.0, 1.0],
                walkable: self.floor_walkable,
            })
        } else {
            None
        }
    }

    fn encroaches_world(&self, center: [f32; 3], radius: f32, half_height: f32) -> bool {
        let Some((bmin, bmax)) = self.blocked_box else {
            return false;
        };
        let exp_min = [bmin[0] - radius, bmin[1] - radius, bmin[2] - half_height];
        let exp_max = [bmax[0] + radius, bmax[1] + radius, bmax[2] + half_height];
        (0..3).all(|k| center[k] >= exp_min[k] && center[k] <= exp_max[k])
    }
}

#[test]
fn off_actor_walks_deterministic_filters_los_and_nan_zero_guards() {
    let mut fx = new_fixture(ParityMode::Off, true);
    let wi = fx.wi;

    // Spawn owner + 3 probes at known locations.
    let loc_origin = make_vec(&fx.w.vm, [0.0, 0.0, 0.0]);
    let owner = spawn(&mut fx.w.vm, wi, &SpawnRequest::new(Some(fx.probe)).with_location(loc_origin))
        .expect("spawn owner")
        .expect("owner live");
    set_prop(&mut fx.w.vm, owner, "Role", Value::Byte(ROLE_AUTHORITY));

    let loc_near = make_vec(&fx.w.vm, [50.0, 0.0, 0.0]);
    let near = spawn(
        &mut fx.w.vm,
        wi,
        &SpawnRequest::new(Some(fx.probe))
            .with_owner(Some(owner))
            .with_location(loc_near),
    )
    .expect("spawn near")
    .expect("near live");
    set_prop(&mut fx.w.vm, near, "bCollideActors", Value::Bool(true));
    attach_cylinder(&mut fx.w.vm, near, fx.cyl, "CylNear", 20.0, 40.0);

    let loc_special = make_vec(&fx.w.vm, [110.0, 0.0, 0.0]);
    let hidden_special = spawn(
        &mut fx.w.vm,
        wi,
        &SpawnRequest::new(Some(fx.special))
            .with_owner(Some(owner))
            .with_location(loc_special),
    )
    .expect("spawn special")
    .expect("special live");
    set_prop(&mut fx.w.vm, hidden_special, "bCollideActors", Value::Bool(true));
    set_prop(&mut fx.w.vm, hidden_special, "bHidden", Value::Bool(true));
    attach_cylinder(&mut fx.w.vm, hidden_special, fx.cyl, "CylSpecial", 30.0, 40.0);

    let loc_wall = make_vec(&fx.w.vm, [200.0, 0.0, 0.0]);
    let behind_wall = spawn(
        &mut fx.w.vm,
        wi,
        &SpawnRequest::new(Some(fx.probe)).with_location(loc_wall),
    )
    .expect("spawn behind_wall")
    .expect("behind_wall live");
    set_prop(&mut fx.w.vm, behind_wall, "bCollideActors", Value::Bool(true));
    attach_cylinder(&mut fx.w.vm, behind_wall, fx.cyl, "CylWall", 15.0, 40.0);

    let loc_dead = make_vec(&fx.w.vm, [10.0, 0.0, 0.0]);
    let dead = spawn(
        &mut fx.w.vm,
        wi,
        &SpawnRequest::new(Some(fx.probe))
            .with_owner(Some(owner))
            .with_location(loc_dead),
    )
    .expect("spawn dead")
    .expect("dead live");
    set_prop(&mut fx.w.vm, dead, "Role", Value::Byte(ROLE_AUTHORITY));
    set_prop(&mut fx.w.vm, dead, "bCollideActors", Value::Bool(true));

    // Populate Attached and Touching arrays with nulls, live, and soon-to-be-destroyed entries.
    set_prop(
        &mut fx.w.vm,
        owner,
        "Attached",
        Value::array(vec![
            Value::Object(None),
            Value::Object(Some(near)),
            Value::Object(Some(dead)),
            Value::Object(Some(hidden_special)),
        ]),
    );
    set_prop(
        &mut fx.w.vm,
        owner,
        "Touching",
        Value::array(vec![
            Value::Object(Some(hidden_special)),
            Value::Object(None),
            Value::Object(Some(dead)),
            Value::Object(Some(near)),
        ]),
    );
    // Destroy `dead` cleanly (clear Touching on dead first; owner still holds stale ref in Attached/Touching).
    assert!(destroy(&mut fx.w.vm, dead).expect("destroy dead"));

    // 1. ChildActors: deterministic spawn order, dead skipped, BaseClass filter works.
    {
        let actors = fx.w.actors();
        let a = actors.borrow();
        assert_eq!(a.walk_children(&fx.w.vm.space, owner, Some(fx.probe)).unwrap(), vec![near, hidden_special]);
        assert_eq!(a.walk_children(&fx.w.vm.space, owner, Some(fx.special)).unwrap(), vec![hidden_special]);
    }

    // 2. BasedActors & TouchingActors: array order preserved, nulls & destroyed skipped.
    {
        let actors = fx.w.actors();
        let a = actors.borrow();
        assert_eq!(a.walk_based(&fx.w.vm.space, owner, Some(fx.probe)).unwrap(), vec![near, hidden_special]);
        assert_eq!(a.walk_based(&fx.w.vm.space, owner, Some(fx.special)).unwrap(), vec![hidden_special]);
        assert_eq!(a.walk_touching(&fx.w.vm.space, owner, Some(fx.probe)).unwrap(), vec![hidden_special, near]);
        assert_eq!(a.walk_touching(&fx.w.vm.space, owner, Some(fx.special)).unwrap(), vec![hidden_special]);
    }

    // 3. RadiusActors: inclusive boundary + NaN/Inf/0/negative guards.
    {
        let actors = fx.w.actors();
        let a = actors.borrow();
        assert_eq!(a.walk_radius(&fx.w.vm.space, [0.0, 0.0, 0.0], 50.0, Some(fx.probe)).unwrap(), vec![owner, near]);
        for bad_r in [0.0, -10.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(a.walk_radius(&fx.w.vm.space, [0.0, 0.0, 0.0], bad_r, Some(fx.probe)).unwrap().is_empty());
        }
        assert!(a.walk_radius(&fx.w.vm.space, [f32::NAN, 0.0, 0.0], 100.0, Some(fx.probe)).unwrap().is_empty());
    }

    // 4. CollidingActors: bCollideActors required; overlap vs point-in-sphere distinguishes `hidden_special`
    //    at X=110 with radius=30 when query radius is 90 (110 - 30 = 80 <= 90, but 110 > 90).
    {
        let actors = fx.w.actors();
        let a = actors.borrow();
        assert_eq!(
            a.walk_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 90.0, false, Some(fx.probe), None).unwrap(),
            vec![near]
        );
        assert_eq!(
            a.walk_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 90.0, true, Some(fx.probe), None).unwrap(),
            vec![near, hidden_special]
        );
        assert!(a.walk_colliding(&fx.w.vm, [0.0, 0.0, 0.0], f32::NAN, true, Some(fx.probe), None).unwrap().is_empty());
        assert!(a.walk_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 0.0, true, Some(fx.probe), None).unwrap().is_empty());
    }

    // 5. OverlappingActors: does NOT require bCollideActors (`owner` included!), honors `bIgnoreHidden`.
    {
        let actors = fx.w.actors();
        let a = actors.borrow();
        assert_eq!(
            a.walk_overlapping(&fx.w.vm.space, [0.0, 0.0, 0.0], 90.0, false, Some(fx.probe)).unwrap(),
            vec![owner, near, hidden_special]
        );
        assert_eq!(
            a.walk_overlapping(&fx.w.vm.space, [0.0, 0.0, 0.0], 90.0, true, Some(fx.probe)).unwrap(),
            vec![owner, near]
        );
    }

    // 6. VisibleActors & VisibleCollidingActors with a wall at X in [140..160]:
    //    `behind_wall` at X=200 is occluded by the wall, `hidden_special` is hidden, `near` is visible.
    install_world_collision_provider(
        &mut fx.w.vm,
        Arc::new(SyntheticWorldCollision {
            blocked_box: Some(([140.0, -50.0, -50.0], [160.0, 50.0, 50.0])),
            floor_z: None,
            floor_walkable: false,
        }),
    )
    .expect("install collision provider");

    {
        let actors = fx.w.actors();
        let a = actors.borrow();
        // VisibleActors with radius=0.0 (unlimited): `owner` and `near` visible; `hidden_special` hidden; `behind_wall` occluded.
        assert_eq!(
            a.walk_visible(&fx.w.vm, [0.0, 0.0, 0.0], 0.0, Some(fx.probe)).unwrap(),
            vec![owner, near]
        );
        // VisibleActors with radius=50.0 (strictly closer): `near` at 50.0 is excluded, only `owner` at 0.0 remains.
        assert_eq!(
            a.walk_visible(&fx.w.vm, [0.0, 0.0, 0.0], 50.0, Some(fx.probe)).unwrap(),
            vec![owner]
        );
        // Negative / NaN radius -> empty.
        assert!(a.walk_visible(&fx.w.vm, [0.0, 0.0, 0.0], -1.0, Some(fx.probe)).unwrap().is_empty());
        assert!(a.walk_visible(&fx.w.vm, [0.0, 0.0, 0.0], f32::NAN, Some(fx.probe)).unwrap().is_empty());

        // VisibleCollidingActors with LOS enabled: `near` visible, `behind_wall` occluded; with `bSkipTraceTest = true`, `behind_wall` included!
        assert_eq!(
            a.walk_visible_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 300.0, true, [0.0, 0.0, 0.0], false, Some(fx.probe), None)
                .unwrap(),
            vec![near]
        );
        assert_eq!(
            a.walk_visible_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 300.0, true, [0.0, 0.0, 0.0], true, Some(fx.probe), None)
                .unwrap(),
            vec![near, behind_wall]
        );
        // Negative or NaN extent -> empty.
        assert!(
            a.walk_visible_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 300.0, true, [-1.0, 0.0, 0.0], false, Some(fx.probe), None)
                .unwrap()
                .is_empty()
        );
        assert!(
            a.walk_visible_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 300.0, true, [f32::NAN, 0.0, 0.0], false, Some(fx.probe), None)
                .unwrap()
                .is_empty()
        );
    }

    // 7. Verify all 8 iterator keys are registered in Off mode.
    for (idx, key) in [
        CHILD_ACTORS_KEY,
        BASED_ACTORS_KEY,
        TOUCHING_ACTORS_KEY,
        RADIUS_ACTORS_KEY,
        COLLIDING_ACTORS_KEY,
        OVERLAPPING_ACTORS_KEY,
        VISIBLE_ACTORS_KEY,
        VISIBLE_COLLIDING_ACTORS_KEY,
    ]
    .iter()
    .enumerate()
    {
        let fpath = ObjectPath::parse(&format!("Engine.Actor.TestIter{idx}")).expect("path");
        let fid = fx
            .w
            .vm
            .declare_function(FunctionDecl::native(fpath, *key))
            .expect("declare iter");
        assert!(fx.w.vm.iterator_for(fid).is_some(), "expected {key} to be bound in Off mode");
    }
}

#[test]
fn off_template_subobject_propagation_and_collision_gated_spawn_beginplay() {
    let mut fx = new_fixture(ParityMode::Off, true);
    let wi = fx.wi;

    // Install a 3D WorldCollisionProvider with a solid wall box X in [90..110], Y in [-100..100], Z in [-50..30],
    // and a walkable floor at Z = 0.0.
    install_world_collision_provider(
        &mut fx.w.vm,
        Arc::new(SyntheticWorldCollision {
            blocked_box: Some(([90.0, -100.0, -50.0], [110.0, 100.0, 30.0])),
            floor_z: Some(0.0),
            floor_walkable: true,
        }),
    )
    .expect("install WorldCollisionProvider");

    // Build an archetype template with custom Payload, bCollideWorld, bCollideActors, bShouldBaseAtStartup,
    // and an owned CylinderComponent (radius=25, half_height=40, CustomTag=777) listed in Components.
    let arch = fx
        .w
        .vm
        .space
        .alloc(fx.probe, "Probe_Archetype", None, Origin::Runtime)
        .expect("alloc archetype");
    set_prop(&mut fx.w.vm, arch, "Payload", Value::Int(1337));
    set_prop(&mut fx.w.vm, arch, "bCollideWorld", Value::Bool(true));
    set_prop(&mut fx.w.vm, arch, "bCollideActors", Value::Bool(true));
    set_prop(&mut fx.w.vm, arch, "bBlockActors", Value::Bool(true));
    set_prop(&mut fx.w.vm, arch, "bShouldBaseAtStartup", Value::Bool(true));

    let arch_cyl = attach_cylinder(&mut fx.w.vm, arch, fx.cyl, "ArchCyl0", 25.0, 40.0);
    set_prop(&mut fx.w.vm, arch_cyl, "CustomTag", Value::Int(777));
    set_prop(&mut fx.w.vm, arch, "Components", Value::array(vec![Value::Object(Some(arch_cyl))]));

    // 1. Clear spawn above floor (Z=80.0): succeeds, deep-copies sub-object component with custom properties,
    //    and post-SetInitialState base search snaps Location.Z to floor_z (0.0) + half_height (40.0) = 40.0!
    let req_clear = SpawnRequest::new(Some(fx.probe))
        .with_template(Some(arch))
        .with_location(make_vec(&fx.w.vm, [0.0, 0.0, 80.0]));
    let a1 = spawn(&mut fx.w.vm, wi, &req_clear)
        .expect("spawn a1")
        .expect("a1 should spawn cleanly");
    assert_eq!(get_prop(&fx.w.vm, a1, "Payload"), Value::Int(1337));
    assert_eq!(read_vec(&fx.w.vm, &get_prop(&fx.w.vm, a1, "Location")), [0.0, 0.0, 40.0]);
    let Value::Object(Some(a1_cyl)) = get_prop(&fx.w.vm, a1, "CollisionComponent") else {
        panic!("a1 missing CollisionComponent");
    };
    assert_ne!(a1_cyl, arch_cyl, "template component must be deep-copied, not shared");
    assert_eq!(fx.w.vm.space.heap.get(a1_cyl).expect("cyl").outer, Some(a1));
    assert_eq!(get_prop(&fx.w.vm, a1_cyl, "CollisionRadius"), Value::Float(25.0));
    assert_eq!(get_prop(&fx.w.vm, a1_cyl, "CollisionHeight"), Value::Float(40.0));
    assert_eq!(get_prop(&fx.w.vm, a1_cyl, "CustomTag"), Value::Int(777));
    assert_eq!(get_prop(&fx.w.vm, a1_cyl, "Owner"), Value::Object(Some(a1)));
    assert_eq!(get_prop(&fx.w.vm, arch_cyl, "Owner"), Value::Object(None), "template component untouched");

    // 2. Spawn inside wall (X=100, Y=0, Z=10): spot search nudges upward past wall (Z=10+40=50 still grazes
    //    30+40=70, Z=10+80=90 is clear!) and then base search snaps to floor or stays above wall.
    let req_wall = SpawnRequest::new(Some(fx.probe))
        .with_template(Some(arch))
        .with_location(make_vec(&fx.w.vm, [100.0, 0.0, 10.0]));
    let a2 = spawn(&mut fx.w.vm, wi, &req_wall)
        .expect("spawn a2")
        .expect("a2 should nudge clear of low wall");
    let a2_loc = read_vec(&fx.w.vm, &get_prop(&fx.w.vm, a2, "Location"));
    assert!(a2_loc[2] >= 70.0 || a2_loc[0] != 100.0, "a2 should have nudged out of wall, got {a2_loc:?}");

    // 3. Post-PreBeginPlay actor-vs-actor encroachment: spawning a second colliding probe right on top of `a1`
    //    at [0, 0, 40] with no_collision_fail = false fails cleanly and tears down the actor!
    let count_before = fx.w.actors().borrow().list().len();
    let req_overlap = SpawnRequest::new(Some(fx.probe))
        .with_template(Some(arch))
        .with_location(make_vec(&fx.w.vm, [0.0, 0.0, 40.0]));
    let tracked = spawn_tracking_inserted(&mut fx.w.vm, wi, &req_overlap).expect("overlap check");
    assert!(
        matches!(tracked, SpawnTracked::DestroyedDuringBeginPlay(_)),
        "overlapping colliding spawn must tear down during BeginPlay, got {tracked:?}"
    );
    assert_eq!(fx.w.actors().borrow().list().len(), count_before, "torn-down actor removed from Actors.list");

    // 4. With `no_collision_fail = true`, overlapping spawn succeeds cleanly!
    let req_force = SpawnRequest::new(Some(fx.probe))
        .with_template(Some(arch))
        .with_location(make_vec(&fx.w.vm, [0.0, 0.0, 40.0]))
        .with_no_collision_fail(true);
    let a3 = spawn(&mut fx.w.vm, wi, &req_force)
        .expect("force spawn")
        .expect("no_collision_fail must bypass encroachment");
    assert_ne!(a3, a1);

    // 5. Non-finite requested location fails spot search cleanly with zero actor allocated.
    let count_before_nan = fx.w.actors().borrow().list().len();
    let req_nan = SpawnRequest::new(Some(fx.probe))
        .with_template(Some(arch))
        .with_location(make_vec(&fx.w.vm, [f32::NAN, 0.0, 0.0]));
    let tracked_nan = spawn_tracking_inserted(&mut fx.w.vm, wi, &req_nan).expect("nan spawn");
    assert_eq!(tracked_nan, SpawnTracked::NotInserted);
    assert_eq!(fx.w.actors().borrow().list().len(), count_before_nan);
}

#[test]
fn reference_mode_preserves_strict_invariants() {
    let mut fx = new_fixture(ParityMode::Reference, true);
    let wi = fx.wi;

    // 1. Installing WorldCollisionProvider is a strict no-op in Reference.
    install_world_collision_provider(
        &mut fx.w.vm,
        Arc::new(SyntheticWorldCollision {
            blocked_box: None,
            floor_z: Some(0.0),
            floor_walkable: true,
        }),
    )
    .expect("no-op in Reference");
    assert!(world_collision_provider(&fx.w.vm).is_none());

    // 2. All 8 new actor walk iterators remain strictly unbound in Reference.
    for key in [
        CHILD_ACTORS_KEY,
        BASED_ACTORS_KEY,
        TOUCHING_ACTORS_KEY,
        RADIUS_ACTORS_KEY,
        COLLIDING_ACTORS_KEY,
        OVERLAPPING_ACTORS_KEY,
        VISIBLE_ACTORS_KEY,
        VISIBLE_COLLIDING_ACTORS_KEY,
    ] {
        fx.w.vm
            .register_iterator(key, std::rc::Rc::new(|_| Ok(IteratorResult::new(1, Vec::new()))))
            .unwrap_or_else(|e| panic!("{key} must be unbound in ParityMode::Reference: {e}"));
    }

    // 3. Template != CDO still refuses with NotYet { NotRead } in Reference.
    let arch = fx
        .w
        .vm
        .space
        .alloc(fx.probe, "RefArch", None, Origin::Runtime)
        .expect("alloc arch");
    let err = spawn(&mut fx.w.vm, wi, &SpawnRequest::new(Some(fx.probe)).with_template(Some(arch)))
        .expect_err("Reference must refuse non-CDO template");
    assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotRead));

    // 4. bCollideWorld on CDO still refuses with NotYet { LayerAbsent } in Reference even after install_world_collision_provider.
    let cdo = fx
        .w
        .vm
        .defs
        .class_default(&mut fx.w.vm.space, "Engine.Probe")
        .expect("Probe CDO");
    set_prop(&mut fx.w.vm, cdo, "bCollideWorld", Value::Bool(true));
    let err = spawn(&mut fx.w.vm, wi, &SpawnRequest::new(Some(fx.probe)))
        .expect_err("Reference must refuse bCollideWorld placement");
    assert!(matches!(err, VmError::NotYet(n) if matches!(n.missing, Missing::LayerAbsent(_))));
}
