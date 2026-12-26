//! Synthetic unit tests for `ow_host::ai` (AGENTS.md rule 9): invented classes, meshes, and collision brushes only.
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_ai::awareness::actions::Locomotion;
use ow_ai::awareness::record::{Exposure, ThreatLevel};
use ow_ai::awareness::vm::{Host, state};
use ow_assets::navmesh::{NONE, PLACED_ACTOR_PREFIX, TRAILING_BYTES, read_navmesh};
use ow_attr::registry::AttributeSystem;
use ow_combat::hit::access::{get, set};
use ow_core::ParityMode;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, PackageBuilder};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::movement::Brush;
use crate::movement::CollisionWorld;
use crate::movement::geom::V3;
use crate::nav::{NavLocomotion, NavMap};

use super::*;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

fn box_brush(lo: V3, hi: V3) -> Brush {
    let points: Vec<_> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&points, &[], 0).unwrap()
}

/// Builds a synthetic `NavMap` over a list of 100x100 uu floor squares at `z`.
fn nav_map_from_squares(cells: &[(i32, i32)], size: f32, z: f32, xc: i32, yc: i32) -> NavMap {
    let mut vertices: Vec<[f32; 3]> = Vec::new();
    let mut triangles: Vec<[u16; 3]> = Vec::new();
    let vertex = |x: i32, y: i32, base: &mut Vec<[f32; 3]>| -> u16 {
        let p = [x as f32 * size, y as f32 * size, z];
        if let Some(i) = base.iter().position(|q| *q == p) {
            return i as u16;
        }
        base.push(p);
        (base.len() - 1) as u16
    };
    for &(x, y) in cells {
        let a = vertex(x, y, &mut vertices);
        let b = vertex(x + 1, y, &mut vertices);
        let c = vertex(x + 1, y + 1, &mut vertices);
        let d = vertex(x, y + 1, &mut vertices);
        triangles.push([a, b, c]);
        triangles.push([c, d, a]);
    }
    let neighbours: Vec<[u16; 3]> = triangles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut n = [NONE; 3];
            for k in 0..3 {
                let e = [t[k], t[(k + 1) % 3]];
                if let Some(j) = triangles.iter().enumerate().position(|(j, u)| {
                    j != i
                        && (0..3).any(|m| {
                            [u[m], u[(m + 1) % 3]] == [e[1], e[0]] || [u[m], u[(m + 1) % 3]] == e
                        })
                }) {
                    n[k] = j as u16;
                }
            }
            n
        })
        .collect();

    let mut t = Vec::new();
    let i32s = |t: &mut Vec<u8>, v: i32| t.extend_from_slice(&v.to_le_bytes());
    let f32s = |t: &mut Vec<u8>, v: f32| t.extend_from_slice(&v.to_le_bytes());
    let u16s = |t: &mut Vec<u8>, v: u16| t.extend_from_slice(&v.to_le_bytes());
    i32s(&mut t, vertices.len() as i32);
    vertices.iter().flatten().for_each(|c| f32s(&mut t, *c));
    i32s(&mut t, triangles.len() as i32);
    for (tri, n) in triangles.iter().zip(neighbours) {
        tri.iter().chain(n.iter()).for_each(|x| u16s(&mut t, *x));
        u16s(&mut t, NONE);
    }
    i32s(&mut t, 0);
    i32s(&mut t, 1);
    f32s(&mut t, 22.0);
    f32s(&mut t, 220.0);
    t.extend_from_slice(&[0; 8]);
    i32s(&mut t, 0);
    let origin = [0.0f32, 0.0, z];
    let cell_size = [size, size, 0.0];
    i32s(&mut t, xc);
    i32s(&mut t, yc);
    origin.iter().chain(cell_size.iter()).for_each(|c| f32s(&mut t, *c));
    let mut lists = Vec::new();
    let mut indices = Vec::new();
    for cy in 0..yc {
        for cx in 0..xc {
            let (x0, y0) = (origin[0] + cx as f32 * size, origin[1] + cy as f32 * size);
            let (x1, y1) = (x0 + size, y0 + size);
            let list: Vec<u16> = triangles
                .iter()
                .enumerate()
                .filter(|(_, tri)| {
                    let xs = tri.map(|v| vertices[v as usize][0]);
                    let ys = tri.map(|v| vertices[v as usize][1]);
                    xs.iter().cloned().fold(f32::MIN, f32::max) >= x0
                        && xs.iter().cloned().fold(f32::MAX, f32::min) <= x1
                        && ys.iter().cloned().fold(f32::MIN, f32::max) >= y0
                        && ys.iter().cloned().fold(f32::MAX, f32::min) <= y1
                })
                .map(|(i, _)| i as u16)
                .collect();
            if list.is_empty() {
                indices.push(-1);
            } else {
                indices.push(lists.len() as i32);
                lists.push(list);
            }
        }
    }
    i32s(&mut t, indices.len() as i32);
    indices.iter().for_each(|i| i32s(&mut t, *i));
    i32s(&mut t, lists.len() as i32);
    for l in &lists {
        i32s(&mut t, l.len() as i32);
        l.iter().for_each(|x| u16s(&mut t, *x));
    }
    i32s(&mut t, 0);
    t.extend(std::iter::repeat_n(0u8, TRAILING_BYTES));

    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let mut payload = vec![0u8; PLACED_ACTOR_PREFIX];
    payload.extend(b.none());
    payload.extend(t);
    let cls = b.add_import("Core", "Class", 0, "GBXNavMesh");
    b.add_export(cls, "GBXNavMesh_0", payload);
    let pkg = Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap();
    NavMap::new(vec![("probe".into(), read_navmesh(&pkg, 1).unwrap())])
}

/// 3x3 ring of 100 uu squares around the center hole (1, 1).
fn ring_nav_map() -> NavMap {
    let cells: Vec<(i32, i32)> = (0..3)
        .flat_map(|y| (0..3).map(move |x| (x, y)))
        .filter(|&c| c != (1, 1))
        .collect();
    nav_map_from_squares(&cells, 100.0, 0.0, 3, 3)
}

/// Straight 3-square corridor along +X at z = 0.
fn strip_nav_map() -> NavMap {
    nav_map_from_squares(&[(0, 0), (1, 0), (2, 0)], 100.0, 0.0, 3, 1)
}

struct ToyWorld {
    vm: Vm,
    dir: PathBuf,
    vector: StructId,
    rotator: StructId,
    pawn_class: ClassId,
    ai_pawn: ObjRef,
    player_pawn: ObjRef,
    mind: ObjRef,
    component: ObjRef,
    nav_handle: ObjRef,
    globals: ObjRef,
}

impl Drop for ToyWorld {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn define_class(vm: &mut Vm, path: &str, base: ClassId, props: &[(&str, PropKind)]) -> ClassId {
    let props = props.iter().map(|(n, k)| decl(vm, n, k.clone())).collect();
    vm.space.classes.define(path, Some(base), props).unwrap()
}

fn make_obj(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
}

fn vec3_val(sid: StructId, v: [f32; 3]) -> Value {
    Value::structure(sid, v.into_iter().map(Value::Float).collect())
}

fn rot_val(sid: StructId, r: Rotator) -> Value {
    Value::structure(sid, vec![Value::Int(r.pitch), Value::Int(r.yaw), Value::Int(r.roll)])
}

/// Builds a synthetic VM world with `Engine.Pawn`, `Engine.Controller`, `WillowGame.WillowMind`,
/// `WillowGame.WillowAIComponent`, targeting iterators, an AI pawn + mind + nav handle, and a player pawn.
fn toy_world(mode: ParityMode) -> ToyWorld {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-ai-test-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let willowgame = {
        let mut t = ScriptToy::new(&[]);
        let core_pkg = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core_pkg, "Object");
        let component = t.class("WillowAIComponent", object);
        let values = ["ETL_NoThreat", "ETL_InThreatRadius", "ETL_SeenInThreatRadius", "ETL_Provoked"];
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
    let files = [("Core.upk", core.as_slice()), ("WillowGame.upk", willowgame.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);

    let core_object = vm.find_class("Core.Object").unwrap();
    let object = vm.space.classes.define("Toy.Object", Some(core_object), vec![]).unwrap();
    let obj_prop = PropKind::Object { class: object };
    let vec_fields = ["X", "Y", "Z"].map(|n| decl(&mut vm, n, PropKind::Float)).to_vec();
    let vector = vm.space.classes.define_struct("Toy.Vector", None, vec_fields).unwrap();
    let rot_fields = ["Pitch", "Yaw", "Roll"].map(|n| decl(&mut vm, n, PropKind::Int)).to_vec();
    let rotator = vm.space.classes.define_struct("Toy.Rotator", None, rot_fields).unwrap();

    let pawn_class = define_class(
        &mut vm,
        "Engine.Pawn",
        object,
        &[
            ("Location", PropKind::Struct(vector)),
            ("Rotation", PropKind::Struct(rotator)),
            ("BaseEyeHeight", PropKind::Float),
            ("Controller", obj_prop.clone()),
            ("Allegiance", obj_prop.clone()),
            ("bCloaked", PropKind::Bool),
            ("bHidden", PropKind::Bool),
            ("bDeleteMe", PropKind::Bool),
            ("bIsDead", PropKind::Bool),
            ("NumAICurrentlyTargeting", PropKind::Int),
            ("CylinderComponent", obj_prop.clone()),
            ("DrivenVehicle", obj_prop.clone()),
        ],
    );
    let cylinder_class = define_class(&mut vm, "Toy.Cylinder", object, &[("CollisionRadius", PropKind::Float)]);
    let allegiance_class = define_class(
        &mut vm,
        "Toy.Allegiance",
        object,
        &[
            ("SelfOpinion", PropKind::Byte { enum_: None }),
            ("DefaultOpinion", PropKind::Byte { enum_: None }),
        ],
    );
    let controller_class = define_class(&mut vm, "Engine.Controller", object, &[("Pawn", obj_prop.clone())]);
    let mind_class = define_class(
        &mut vm,
        "WillowGame.WillowMind",
        controller_class,
        &[
            ("AIComponent", obj_prop.clone()),
            ("SightViewCone", PropKind::Float),
            ("MinAggroTimeToConsiderAwareOfTarget", PropKind::Float),
            ("bProvoked", PropKind::Bool),
            ("ProvokedLocation", PropKind::Struct(vector)),
        ],
    );
    let comp_class = define_class(
        &mut vm,
        "WillowGame.WillowAIComponent",
        object,
        &[
            ("AIDef", obj_prop.clone()),
            ("TargetingDef", obj_prop.clone()),
            ("UpdateRate", PropKind::Float),
            ("LastStateUpdateTime", PropKind::Float),
            ("LastTargetUpdateTime", PropKind::Float),
            ("CurrentTarget", obj_prop.clone()),
            ("ScriptedTarget", obj_prop.clone()),
            ("Holds", PropKind::Array(Box::new(PropKind::Int))),
        ],
    );
    let aidef_class = define_class(&mut vm, "Toy.AIDef", object, &[("TargetSearchRadius", PropKind::Float)]);
    let targeting_class = define_class(
        &mut vm,
        "Toy.TargetingDef",
        object,
        &[
            ("bOverrideSearchRadius", PropKind::Bool),
            ("SearchRadius", PropKind::Float),
            ("bCanTargetFriendlies", PropKind::Bool),
            ("CanTargetIf", obj_prop.clone()),
            ("StopTargetingIf", obj_prop.clone()),
            ("CanTargetFriendliesIf", obj_prop.clone()),
            ("Knowledge", PropKind::Array(Box::new(obj_prop.clone()))),
            ("Prioritization", PropKind::Array(Box::new(obj_prop.clone()))),
        ],
    );
    let k_threat = define_class(&mut vm, "WillowGame.WillowTI_CalcThreat", object, &[]);
    let k_can_fire = define_class(&mut vm, "WillowGame.WillowTI_CalcCanFire", object, &[]);
    let k_exposure = define_class(&mut vm, "WillowGame.WillowTI_CalcExposure", object, &[]);
    let k_distances = define_class(&mut vm, "WillowGame.WillowTI_CalcDistances", object, &[]);
    let p_exposed = define_class(
        &mut vm,
        "GearboxFramework.TargetIteratorPrioritizeExposedTargets",
        object,
        &[("Weight", PropKind::Float)],
    );
    let p_nearby = define_class(
        &mut vm,
        "GearboxFramework.TargetIteratorPrioritizeNearbyTarget",
        object,
        &[("Weight", PropKind::Float), ("MaxDistance", PropKind::Float)],
    );
    let globals_class = define_class(&mut vm, "Toy.Globals", object, &[("AICloseThreatRadius", PropKind::Float)]);
    let handle_class = define_class(&mut vm, "Toy.NavHandle", object, &[]);

    let ai_alleg = make_obj(&mut vm, allegiance_class, "AiAlleg");
    set(&mut vm, ai_alleg, "SelfOpinion", Value::Byte(2)).unwrap(); // Friendly to self
    set(&mut vm, ai_alleg, "DefaultOpinion", Value::Byte(0)).unwrap(); // Enemy to others
    let player_alleg = make_obj(&mut vm, allegiance_class, "PlayerAlleg");
    set(&mut vm, player_alleg, "SelfOpinion", Value::Byte(2)).unwrap();
    set(&mut vm, player_alleg, "DefaultOpinion", Value::Byte(0)).unwrap();

    let cyl = make_obj(&mut vm, cylinder_class, "Cyl");
    set(&mut vm, cyl, "CollisionRadius", Value::Float(22.0)).unwrap();

    let ai_pawn = make_obj(&mut vm, pawn_class, "AiPawn");
    let mind = make_obj(&mut vm, mind_class, "AiMind");
    let component = make_obj(&mut vm, comp_class, "AiComp");
    let nav_handle = make_obj(&mut vm, handle_class, "NavHandle");

    set(&mut vm, ai_pawn, "Location", vec3_val(vector, [50.0, 50.0, 80.0])).unwrap();
    set(&mut vm, ai_pawn, "Rotation", rot_val(rotator, Rotator::new(0, 0, 0))).unwrap();
    set(&mut vm, ai_pawn, "BaseEyeHeight", Value::Float(70.0)).unwrap();
    set(&mut vm, ai_pawn, "Controller", Value::Object(Some(mind))).unwrap();
    set(&mut vm, ai_pawn, "Allegiance", Value::Object(Some(ai_alleg))).unwrap();
    set(&mut vm, ai_pawn, "CylinderComponent", Value::Object(Some(cyl))).unwrap();

    let player_pawn = make_obj(&mut vm, pawn_class, "PlayerPawn");
    let player_ctrl = make_obj(&mut vm, controller_class, "PlayerCtrl");
    set(&mut vm, player_ctrl, "Pawn", Value::Object(Some(player_pawn))).unwrap();
    set(&mut vm, player_pawn, "Location", vec3_val(vector, [1200.0, 50.0, 80.0])).unwrap();
    set(&mut vm, player_pawn, "Rotation", rot_val(rotator, Rotator::new(0, 32768, 0))).unwrap();
    set(&mut vm, player_pawn, "BaseEyeHeight", Value::Float(70.0)).unwrap();
    set(&mut vm, player_pawn, "Controller", Value::Object(Some(player_ctrl))).unwrap();
    set(&mut vm, player_pawn, "Allegiance", Value::Object(Some(player_alleg))).unwrap();

    let aidef = make_obj(&mut vm, aidef_class, "AiDef");
    set(&mut vm, aidef, "TargetSearchRadius", Value::Float(4096.0)).unwrap();
    let targeting = make_obj(&mut vm, targeting_class, "TargetingDef");
    let knowledge = vec![
        Value::Object(Some(make_obj(&mut vm, k_threat, "KThreat"))),
        Value::Object(Some(make_obj(&mut vm, k_can_fire, "KCanFire"))),
        Value::Object(Some(make_obj(&mut vm, k_exposure, "KExposure"))),
        Value::Object(Some(make_obj(&mut vm, k_distances, "KDist"))),
    ];
    let pe = make_obj(&mut vm, p_exposed, "PExp");
    set(&mut vm, pe, "Weight", Value::Float(1.0)).unwrap();
    let pn = make_obj(&mut vm, p_nearby, "PNear");
    set(&mut vm, pn, "Weight", Value::Float(1.0)).unwrap();
    set(&mut vm, pn, "MaxDistance", Value::Float(4096.0)).unwrap();
    set(&mut vm, targeting, "Knowledge", Value::Array(Rc::new(knowledge))).unwrap();
    set(
        &mut vm,
        targeting,
        "Prioritization",
        Value::Array(Rc::new(vec![Value::Object(Some(pe)), Value::Object(Some(pn))])),
    )
    .unwrap();

    set(&mut vm, component, "AIDef", Value::Object(Some(aidef))).unwrap();
    set(&mut vm, component, "TargetingDef", Value::Object(Some(targeting))).unwrap();
    set(&mut vm, component, "UpdateRate", Value::Float(0.2)).unwrap();

    set(&mut vm, mind, "Pawn", Value::Object(Some(ai_pawn))).unwrap();
    set(&mut vm, mind, "AIComponent", Value::Object(Some(component))).unwrap();
    set(&mut vm, mind, "SightViewCone", Value::Float(0.0)).unwrap();
    set(&mut vm, mind, "MinAggroTimeToConsiderAwareOfTarget", Value::Float(0.1)).unwrap();

    let globals = make_obj(&mut vm, globals_class, "Globals");
    set(&mut vm, globals, "AICloseThreatRadius", Value::Float(500.0)).unwrap();

    ToyWorld {
        vm,
        dir,
        vector,
        rotator,
        pawn_class,
        ai_pawn,
        player_pawn,
        mind,
        component,
        nav_handle,
        globals,
    }
}

fn read_loc(vm: &Vm, o: ObjRef) -> [f32; 3] {
    read_location(vm, o, "test").unwrap().2
}

fn read_rot(vm: &Vm, o: ObjRef) -> Rotator {
    read_rotation(vm, o, "test").unwrap().2
}

// ---------------------------------------------------------------------------------------------------------------
// Senses & line-of-sight tests
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn line_of_sight_distinguishes_clear_half_cover_and_occluded() {
    let mut w = toy_world(ParityMode::Off);
    let floor = box_brush([-100.0, -100.0, -100.0], [1500.0, 200.0, 0.0]);

    // 1. Open floor: both eye (z=150) and center (z=80) are clear -> exposure 1.0 (Full).
    let mut clear_senses = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![floor.clone()])));
    let exp = clear_senses.exposure(&mut w.vm, w.ai_pawn, w.player_pawn).unwrap();
    assert_eq!(exp, 1.0);
    assert_eq!(Exposure::of(exp), Exposure::Full);
    assert!(clear_senses.has_line_of_sight(&w.vm, w.ai_pawn, w.player_pawn).unwrap());

    // 2. Full wall (z = 0..300) between x = 500 and x = 550 -> both rays blocked -> exposure 0.0 (None).
    let tall_wall = box_brush([500.0, -100.0, 0.0], [550.0, 200.0, 300.0]);
    let mut blocked_senses = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![floor.clone(), tall_wall])));
    let exp = blocked_senses.exposure(&mut w.vm, w.ai_pawn, w.player_pawn).unwrap();
    assert_eq!(exp, 0.0);
    assert_eq!(Exposure::of(exp), Exposure::None);
    assert!(!blocked_senses.has_line_of_sight(&w.vm, w.ai_pawn, w.player_pawn).unwrap());

    // 3. Waist-high cover (z = 0..130) at x = 600..650: blocks ray from viewer eye (z=150) to player torso (z=80,
    //    height ~115 at x=625) while leaving eye-to-eye ray (z=150) clear -> exposure 0.5 (Half).
    let low_wall = box_brush([600.0, -100.0, 0.0], [650.0, 200.0, 130.0]);
    let mut half_senses = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![floor, low_wall])));
    let exp = half_senses.exposure(&mut w.vm, w.ai_pawn, w.player_pawn).unwrap();
    assert_eq!(exp, 0.5);
    assert_eq!(Exposure::of(exp), Exposure::Half);
    assert!(half_senses.has_line_of_sight(&w.vm, w.ai_pawn, w.player_pawn).unwrap());
}

#[test]
fn eye_height_uses_override_then_vm_property_then_default() {
    let mut w = toy_world(ParityMode::Off);
    // Low barrier up to z = 130 between viewer (x=50, z=80) and target (x=1200, z=80).
    // At x = 550, ray from (50, 150) to (1200, 80) is at z = 119.6 (< 130, blocked), while eye-to-eye at z = 150 clears it.
    let wall = box_brush([500.0, -100.0, 0.0], [550.0, 200.0, 130.0]);
    let mut senses = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![wall])));

    // Set VM BaseEyeHeight = 10 -> eye at z = 90 (below 130) -> fully occluded.
    set(&mut w.vm, w.ai_pawn, "BaseEyeHeight", Value::Float(10.0)).unwrap();
    set(&mut w.vm, w.player_pawn, "BaseEyeHeight", Value::Float(10.0)).unwrap();
    assert_eq!(senses.exposure(&mut w.vm, w.ai_pawn, w.player_pawn).unwrap(), 0.0);

    // Override both eye heights in the registry to 70 -> eye at z = 150 (above 130) -> eye clear, torso blocked -> 0.5.
    senses.register_ai(w.ai_pawn, Some(70.0)).unwrap();
    senses.register_player(w.player_pawn, Some(70.0)).unwrap();
    assert_eq!(senses.exposure(&mut w.vm, w.ai_pawn, w.player_pawn).unwrap(), 0.5);

    // Actor class declaring no BaseEyeHeight falls back to HostAiSenses::default_eye_height (70.0 -> eye at 150 -> 0.5).
    let core_obj = w.vm.find_class("Core.Object").unwrap();
    let bare_class = define_class(&mut w.vm, "Toy.BareActor", core_obj, &[("Location", PropKind::Struct(w.vector))]);
    let bare_a = make_obj(&mut w.vm, bare_class, "BareA");
    let bare_b = make_obj(&mut w.vm, bare_class, "BareB");
    set(&mut w.vm, bare_a, "Location", vec3_val(w.vector, [50.0, 50.0, 80.0])).unwrap();
    set(&mut w.vm, bare_b, "Location", vec3_val(w.vector, [1200.0, 50.0, 80.0])).unwrap();
    assert_eq!(senses.exposure(&mut w.vm, bare_a, bare_b).unwrap(), 0.5);

    // Zero target eye height collapses to single-sample check (0.0 or 1.0, never 0.5).
    assert_eq!(senses.exposure_between_points([50.0, 50.0, 150.0], [1200.0, 50.0, 80.0], 0.0).unwrap(), 0.0);
    assert_eq!(senses.exposure_between_points([50.0, 50.0, 150.0], [1200.0, 50.0, 150.0], 0.0).unwrap(), 1.0);
}

#[test]
fn senses_adapter_exposes_ow_ai_senses_trait_and_start_solid_is_occluded() {
    use ow_ai::awareness::Senses;
    let mut w = toy_world(ParityMode::Off);
    let enclosing = box_brush([0.0, 0.0, 0.0], [200.0, 200.0, 250.0]);
    let mut senses_solid = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![enclosing])));
    let los = senses_solid.line_of_sight([50.0, 50.0, 150.0], [1200.0, 50.0, 150.0]).unwrap();
    assert!(!los.clear);
    assert!(los.start_solid);
    assert_eq!(senses_solid.exposure(&mut w.vm, w.ai_pawn, w.player_pawn).unwrap(), 0.0);

    // Clear world through ow_ai::awareness::Senses via HostAiSenses::as_senses.
    let mut senses_clear = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![])));
    senses_clear.register_player(w.player_pawn, None).unwrap();
    senses_clear.register_ai(w.ai_pawn, None).unwrap();
    {
        let mut s = senses_clear.as_senses(&mut w.vm);
        assert_eq!(s.targetables().unwrap(), vec![w.player_pawn, w.ai_pawn]);
        assert!(s.is_registered(w.player_pawn).unwrap());
        assert_eq!(s.exposure(w.ai_pawn, w.player_pawn).unwrap(), 1.0);
        assert!(s.facts(w.player_pawn).unwrap().can_be_targeted);
        assert_eq!(s.tested_actor(w.mind).unwrap(), w.ai_pawn);
    }
}

#[test]
fn targetable_registry_tracks_order_roles_flags_and_cleanup() {
    let mut w = toy_world(ParityMode::Off);
    let extra_ai = make_obj(&mut w.vm, w.pawn_class, "ExtraAi");
    set(&mut w.vm, extra_ai, "Location", vec3_val(w.vector, [300.0, 50.0, 80.0])).unwrap();
    set(&mut w.vm, extra_ai, "Rotation", rot_val(w.rotator, Rotator::default())).unwrap();

    let mut senses = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![])));
    assert!(!senses.is_registered(&mut w.vm, w.player_pawn).unwrap());
    assert!(!senses.can_be_targeted(&mut w.vm, w.player_pawn).unwrap());

    senses.register_player(w.player_pawn, None).unwrap();
    senses.register_ai(w.ai_pawn, None).unwrap();
    senses.register_ai(extra_ai, Some(60.0)).unwrap();

    assert_eq!(senses.targetables(&mut w.vm).unwrap(), vec![w.player_pawn, w.ai_pawn, extra_ai]);
    assert_eq!(senses.players(), vec![w.player_pawn]);
    assert_eq!(senses.ai_actors(), vec![w.ai_pawn, extra_ai]);
    assert!(senses.is_registered(&mut w.vm, w.player_pawn).unwrap());
    assert!(senses.can_be_targeted(&mut w.vm, w.player_pawn).unwrap());

    // Updating an existing registration preserves order without duplicating.
    senses.register_player(w.player_pawn, Some(72.0)).unwrap();
    assert_eq!(senses.targetables(&mut w.vm).unwrap(), vec![w.player_pawn, w.ai_pawn, extra_ai]);
    assert_eq!(senses.entry(w.player_pawn).unwrap().eye_height, Some(72.0));

    // Toggle targetable flag, bIsDead, bDeleteMe.
    assert!(senses.set_targetable(extra_ai, false));
    assert!(!senses.can_be_targeted(&mut w.vm, extra_ai).unwrap());
    assert!(senses.set_targetable(extra_ai, true));
    assert!(senses.can_be_targeted(&mut w.vm, extra_ai).unwrap());

    set(&mut w.vm, extra_ai, "bIsDead", Value::Bool(true)).unwrap();
    assert!(!senses.can_be_targeted(&mut w.vm, extra_ai).unwrap());
    set(&mut w.vm, extra_ai, "bIsDead", Value::Bool(false)).unwrap();

    set(&mut w.vm, extra_ai, "bDeleteMe", Value::Bool(true)).unwrap();
    assert!(!senses.can_be_targeted(&mut w.vm, extra_ai).unwrap());
    assert_eq!(senses.prune_destroyed(&w.vm).unwrap(), 1);
    assert_eq!(senses.targetables(&mut w.vm).unwrap(), vec![w.player_pawn, w.ai_pawn]);

    // Unregister preserves remaining order.
    assert!(senses.unregister_targetable(w.player_pawn));
    assert!(!senses.unregister_targetable(w.player_pawn));
    assert_eq!(senses.targetables(&mut w.vm).unwrap(), vec![w.ai_pawn]);
}

#[test]
fn distance_and_facing_queries_match_awareness_geometry() {
    let mut w = toy_world(ParityMode::Off);
    set(&mut w.vm, w.ai_pawn, "Location", vec3_val(w.vector, [0.0, 0.0, 100.0])).unwrap();
    set(&mut w.vm, w.ai_pawn, "Rotation", rot_val(w.rotator, Rotator::new(0, 0, 0))).unwrap(); // +X
    set(&mut w.vm, w.player_pawn, "Location", vec3_val(w.vector, [300.0, 400.0, 200.0])).unwrap();
    set(&mut w.vm, w.player_pawn, "Rotation", rot_val(w.rotator, Rotator::new(0, 32768, 0))).unwrap(); // -X

    let senses = HostAiSenses::new(Rc::new(CollisionWorld::new(vec![])));
    let g = senses.target_geometry(&w.vm, w.ai_pawn, w.player_pawn).unwrap();
    assert!((g.distance_2d - 500.0).abs() < 1e-4, "{}", g.distance_2d);
    assert!((g.distance_vertical - 100.0).abs() < 1e-4, "{}", g.distance_vertical);
    let expected_3d = ow_core::num::sqrt_f64(300.0 * 300.0 + 400.0 * 400.0 + 100.0 * 100.0) as f32;
    assert!((g.distance_3d - expected_3d).abs() < 1e-3, "{}", g.distance_3d);
    assert!((g.dot_to_target - (300.0 / expected_3d)).abs() < 1e-4, "{}", g.dot_to_target);
    assert!((g.dot_from_target - (300.0 / expected_3d)).abs() < 1e-4, "{}", g.dot_from_target);
    assert!((g.dot_target_facing - (-1.0)).abs() < 1e-4, "{}", g.dot_target_facing);

    assert!(senses.in_view_cone(&w.vm, w.ai_pawn, w.player_pawn, 0.5).unwrap());
    assert!(!senses.in_view_cone(&w.vm, w.ai_pawn, w.player_pawn, 0.9).unwrap());
    // Turn viewer away (-X): target is now behind.
    set(&mut w.vm, w.ai_pawn, "Rotation", rot_val(w.rotator, Rotator::new(0, 32768, 0))).unwrap();
    assert!(!senses.in_view_cone(&w.vm, w.ai_pawn, w.player_pawn, 0.0).unwrap());
}

#[test]
fn awareness_tick_acquires_visible_player_and_ignores_occluded_player() {
    // Open line of sight: AI at (50,50,80) facing +X, player at (1200,50,80) outside proximity radius (500).
    let floor = box_brush([-100.0, -100.0, -100.0], [1500.0, 200.0, 0.0]);
    let mut w_clear = toy_world(ParityMode::Off);
    let mut rt_clear = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor.clone()])), Rc::new(strip_nav_map()));
    rt_clear.install_into_vm(&mut w_clear.vm, w_clear.globals).unwrap();
    rt_clear.register_player(w_clear.player_pawn, None).unwrap();
    rt_clear
        .register_ai_pawn(AiPawnRegistration::new(
            w_clear.ai_pawn,
            PawnMoveParams::new(22.0, 80.0, 300.0).unwrap(),
        ))
        .unwrap();

    // Tick 1 at t = 0.25s: adds target and computes exposure = 1.0 (CalcThreat runs before CalcExposure).
    w_clear.vm.clock.advance(0.25);
    let r1 = rt_clear.tick_mind(&mut w_clear.vm, w_clear.mind, w_clear.globals).unwrap();
    assert!(r1.target_update);
    assert_eq!(r1.added, vec![w_clear.player_pawn]);

    // Tick 2 at t = 0.50s: CalcThreat sees previous exposure = Full & dot_to_target > 0 -> raises threat to Seen & acquires!
    w_clear.vm.clock.advance(0.25);
    rt_clear.tick_mind(&mut w_clear.vm, w_clear.mind, w_clear.globals).unwrap();
    let st = state(&w_clear.vm, w_clear.mind).unwrap();
    assert_eq!(st.current, Some(w_clear.player_pawn));
    assert_eq!(st.record(w_clear.player_pawn).unwrap().threat, ThreatLevel::SeenInThreatRadius);
    assert_eq!(get(&mut w_clear.vm, w_clear.component, "CurrentTarget").unwrap(), Some(Value::Object(Some(w_clear.player_pawn))));

    // Occluded by wall: AI adds target record, but exposure stays 0.0 so threat stays InThreatRadius and CurrentTarget stays None.
    let wall = box_brush([500.0, -100.0, 0.0], [550.0, 200.0, 300.0]);
    let mut w_occ = toy_world(ParityMode::Off);
    let mut rt_occ = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor, wall])), Rc::new(strip_nav_map()));
    rt_occ.install_into_vm(&mut w_occ.vm, w_occ.globals).unwrap();
    rt_occ.register_player(w_occ.player_pawn, None).unwrap();
    rt_occ
        .register_ai_pawn(AiPawnRegistration::new(
            w_occ.ai_pawn,
            PawnMoveParams::new(22.0, 80.0, 300.0).unwrap(),
        ))
        .unwrap();

    w_occ.vm.clock.advance(0.25);
    rt_occ.tick_mind(&mut w_occ.vm, w_occ.mind, w_occ.globals).unwrap();
    w_occ.vm.clock.advance(0.25);
    rt_occ.tick_mind(&mut w_occ.vm, w_occ.mind, w_occ.globals).unwrap();
    let st_occ = state(&w_occ.vm, w_occ.mind).unwrap();
    assert_eq!(st_occ.current, None);
    assert_eq!(st_occ.record(w_occ.player_pawn).unwrap().exposure, Exposure::None);
    assert_eq!(st_occ.record(w_occ.player_pawn).unwrap().threat, ThreatLevel::InThreatRadius);
}

// ---------------------------------------------------------------------------------------------------------------
// Deterministic waypoint path-following, obstacle refusal, and stall detection tests
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn path_follower_walks_around_ring_to_arrival_deterministically() {
    let floor = box_brush([-100.0, -100.0, -100.0], [400.0, 400.0, 0.0]);
    let run_once = || {
        let mut w = toy_world(ParityMode::Off);
        set(&mut w.vm, w.ai_pawn, "Location", vec3_val(w.vector, [50.0, 50.0, 80.0])).unwrap();
        set(&mut w.vm, w.ai_pawn, "Rotation", rot_val(w.rotator, Rotator::new(12, 0, -7))).unwrap();

        let mut rt = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor.clone()])), Rc::new(ring_nav_map()));
        let params = PawnMoveParams::new(22.0, 80.0, 200.0).unwrap();
        rt.register_ai_pawn(AiPawnRegistration::new(w.ai_pawn, params).with_nav_handle(w.nav_handle))
            .unwrap();

        // Create path through NavLocomotion trait (same seam VM script uses).
        assert!(
            rt.locomotion()
                .borrow_mut()
                .create_path(&mut w.vm, w.nav_handle, [250.0, 250.0, 0.0])
                .unwrap()
        );

        let mut trace = Vec::new();
        for _ in 0..80 {
            let step = rt.step_pawn_locomotion(&mut w.vm, w.ai_pawn, 0.1).unwrap();
            // Pitch and roll are preserved while yaw tracks travel direction.
            assert_eq!(step.rotation.pitch, 12);
            assert_eq!(step.rotation.roll, -7);
            // Pawn never enters the center hole (100..200, 100..200).
            assert!(
                !(step.location[0] > 100.5 && step.location[0] < 199.5 && step.location[1] > 100.5 && step.location[1] < 199.5),
                "pawn crossed hole at {:?}",
                step.location
            );
            trace.push((step.status.clone(), step.location, step.rotation, step.moved));
            if step.status == FollowStatus::Arrived {
                break;
            }
        }
        assert_eq!(trace.last().unwrap().0, FollowStatus::Arrived);
        let final_loc = read_loc(&w.vm, w.ai_pawn);
        assert!((final_loc[0] - 250.0).abs() <= 16.0, "{final_loc:?}");
        assert!((final_loc[1] - 250.0).abs() <= 16.0, "{final_loc:?}");
        assert!(rt.locomotion().borrow_mut().reached_destination(&mut w.vm, w.ai_pawn).unwrap());
        trace
    };

    let first = run_once();
    let second = run_once();
    assert_eq!(first, second, "identical inputs must produce bit-identical path-following");
}

#[test]
fn path_follower_clamps_yaw_when_max_turn_rate_is_configured() {
    let floor = box_brush([-100.0, -100.0, -100.0], [400.0, 400.0, 0.0]);
    let mut w = toy_world(ParityMode::Off);
    // Pawn at (50,50,80) facing -Y (-16384), moving along +X (desired yaw 0).
    set(&mut w.vm, w.ai_pawn, "Location", vec3_val(w.vector, [50.0, 50.0, 80.0])).unwrap();
    set(&mut w.vm, w.ai_pawn, "Rotation", rot_val(w.rotator, Rotator::new(0, -16384, 0))).unwrap();

    let mut rt = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor])), Rc::new(strip_nav_map()));
    let params = PawnMoveParams::new(22.0, 80.0, 100.0)
        .unwrap()
        .with_max_turn_rate(Some(8192.0))
        .unwrap();
    rt.register_ai_pawn(AiPawnRegistration::new(w.ai_pawn, params)).unwrap();
    assert!(rt.request_path(&w.vm, w.ai_pawn, [250.0, 50.0, 0.0]).unwrap());

    // dt = 0.25 -> max turn delta = 2048 -> yaw moves from -16384 toward desired yaw by <= 2048.
    let step = rt.step_pawn_locomotion(&mut w.vm, w.ai_pawn, 0.25).unwrap();
    assert_eq!(step.status, FollowStatus::Following);
    let dyaw = normalize_axis(step.rotation.yaw.wrapping_sub(-16384));
    assert_eq!(dyaw, 2048);
    assert_eq!(read_rot(&w.vm, w.ai_pawn), step.rotation);
}

#[test]
fn path_follower_refuses_blocked_path_and_missing_floor_without_writing() {
    let floor = box_brush([-100.0, -100.0, -100.0], [400.0, 400.0, 0.0]);
    let wall = box_brush([140.0, -100.0, 0.0], [160.0, 200.0, 200.0]);

    // Case 1: wall blocks NavPath::check_collision -> Blocked, zero VM heap writes.
    let mut w = toy_world(ParityMode::Off);
    let start_loc = [50.0f32, 50.0, 80.0];
    set(&mut w.vm, w.ai_pawn, "Location", vec3_val(w.vector, start_loc)).unwrap();
    let mut loco = NavLocomotion::new(Rc::new(strip_nav_map()));
    loco.register(w.nav_handle, w.ai_pawn, 22.0);
    assert!(loco.create_path(&mut w.vm, w.nav_handle, [250.0, 50.0, 0.0]).unwrap());

    let mut follower = PathFollower::new(Rc::new(CollisionWorld::new(vec![floor.clone(), wall.clone()])));
    follower.register_pawn(w.ai_pawn, PawnMoveParams::new(22.0, 80.0, 200.0).unwrap()).unwrap();
    let writes_before = w.vm.space.heap.committed_writes();
    let step = follower.step_pawn(&mut w.vm, &loco, w.ai_pawn, 0.1).unwrap();
    assert!(matches!(step.status, FollowStatus::Blocked { .. }), "{:?}", step.status);
    assert_eq!(step.moved, 0.0);
    assert_eq!(w.vm.space.heap.committed_writes(), writes_before);
    assert_eq!(read_loc(&w.vm, w.ai_pawn), start_loc);

    // Case 2: HostAiRuntime::request_path refuses the wall-blocked route at request time.
    let mut rt_wall = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor, wall])), Rc::new(strip_nav_map()));
    rt_wall
        .register_ai_pawn(AiPawnRegistration::new(
            w.ai_pawn,
            PawnMoveParams::new(22.0, 80.0, 200.0).unwrap(),
        ))
        .unwrap();
    assert!(!rt_wall.request_path(&w.vm, w.ai_pawn, [250.0, 50.0, 0.0]).unwrap());
    assert!(rt_wall.locomotion().borrow().path_of(w.ai_pawn).is_none());

    // Case 3: missing floor -> Blocked, zero writes.
    let mut follower_empty = PathFollower::new(Rc::new(CollisionWorld::new(vec![])));
    follower_empty
        .register_pawn(w.ai_pawn, PawnMoveParams::new(22.0, 80.0, 200.0).unwrap())
        .unwrap();
    let writes_before = w.vm.space.heap.committed_writes();
    let step = follower_empty.step_pawn(&mut w.vm, &loco, w.ai_pawn, 0.1).unwrap();
    assert!(matches!(step.status, FollowStatus::Blocked { .. }));
    assert_eq!(w.vm.space.heap.committed_writes(), writes_before);
}

#[test]
fn path_follower_detects_per_step_sweep_obstacle_and_stall() {
    let floor = box_brush([-100.0, -100.0, -100.0], [400.0, 400.0, 0.0]);

    // Case 1: NavPath lies along y = 50 (clear floor), but pawn is offset at y = 200 behind a pillar at y = 120..140,
    // so check_collision passes on the path itself while the per-step cylinder sweep from the pawn's actual Location hits the pillar.
    let pillar = box_brush([20.0, 120.0, 0.0], [180.0, 140.0, 200.0]);
    let mut w = toy_world(ParityMode::Off);
    let nav = strip_nav_map();
    let path = nav.find_path([50.0, 50.0, 0.0], [250.0, 50.0, 0.0], 22.0).unwrap();
    let mut loco = NavLocomotion::new(Rc::new(nav));
    loco.set_path(w.ai_pawn, path);

    let offset_loc = [50.0f32, 200.0, 80.0 + (2.0 * SKIN) as f32];
    set(&mut w.vm, w.ai_pawn, "Location", vec3_val(w.vector, offset_loc)).unwrap();
    let mut follower = PathFollower::new(Rc::new(CollisionWorld::new(vec![floor.clone(), pillar])));
    follower.register_pawn(w.ai_pawn, PawnMoveParams::new(22.0, 80.0, 300.0).unwrap()).unwrap();

    let writes_before = w.vm.space.heap.committed_writes();
    let step = follower.step_pawn(&mut w.vm, &loco, w.ai_pawn, 0.5).unwrap();
    assert!(matches!(step.status, FollowStatus::Blocked { .. }), "{:?}", step.status);
    assert_eq!(step.moved, 0.0);
    assert_eq!(w.vm.space.heap.committed_writes(), writes_before);

    // Case 2: Stall detection when speed is too slow to cover stall_min_progress within stall_timeout.
    let mut w2 = toy_world(ParityMode::Off);
    set(&mut w2.vm, w2.ai_pawn, "Location", vec3_val(w2.vector, [50.0, 50.0, 80.0])).unwrap();
    let mut rt = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor])), Rc::new(strip_nav_map()));
    let slow = PawnMoveParams::new(22.0, 80.0, 1.0)
        .unwrap()
        .with_stall_detection(10.0, 0.5)
        .unwrap();
    rt.register_ai_pawn(AiPawnRegistration::new(w2.ai_pawn, slow)).unwrap();
    assert!(rt.request_path(&w2.vm, w2.ai_pawn, [250.0, 50.0, 0.0]).unwrap());

    let s1 = rt.step_pawn_locomotion(&mut w2.vm, w2.ai_pawn, 0.25).unwrap();
    assert_eq!(s1.status, FollowStatus::Following);
    let s2 = rt.step_pawn_locomotion(&mut w2.vm, w2.ai_pawn, 0.25).unwrap();
    assert_eq!(s2.status, FollowStatus::Stalled);
    // A new path generation clears the stalled state cleanly.
    assert!(rt.request_path(&w2.vm, w2.ai_pawn, [250.0, 50.0, 0.0]).unwrap());
    let s3 = rt.step_pawn_locomotion(&mut w2.vm, w2.ai_pawn, 0.1).unwrap();
    assert_eq!(s3.status, FollowStatus::Following);
}

// ---------------------------------------------------------------------------------------------------------------
// ParityMode::Reference invariance and strict preflight tests
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn reference_mode_refuses_all_host_ai_seams_write_free() {
    let floor = box_brush([-100.0, -100.0, -100.0], [400.0, 400.0, 0.0]);
    let mut w = toy_world(ParityMode::Reference);
    let mut rt = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor])), Rc::new(strip_nav_map()));
    let params = PawnMoveParams::new(22.0, 80.0, 200.0).unwrap();
    rt.register_player(w.player_pawn, None).unwrap();
    rt.register_ai_pawn(AiPawnRegistration::new(w.ai_pawn, params).with_nav_handle(w.nav_handle))
        .unwrap();

    let entry = marks(&w.vm);

    assert!(matches!(rt.install_into_vm(&mut w.vm, w.globals), Err(VmError::NotYet(_))));
    assert!(matches!(rt.request_path(&w.vm, w.ai_pawn, [250.0, 50.0, 0.0]), Err(VmError::NotYet(_))));
    assert!(matches!(rt.step_pawn_locomotion(&mut w.vm, w.ai_pawn, 0.1), Err(VmError::NotYet(_))));
    assert!(matches!(rt.step_locomotion(&mut w.vm, 0.1), Err(VmError::NotYet(_))));
    assert!(matches!(rt.tick_mind(&mut w.vm, w.mind, w.globals), Err(VmError::NotYet(_))));
    assert!(matches!(rt.tick_brain(&mut w.vm, w.mind, w.globals, 0.1), Err(VmError::NotYet(_))));
    assert!(matches!(rt.step(&mut w.vm, w.globals, 0.1), Err(VmError::NotYet(_))));
    assert!(matches!(rt.sync_destroyed(&w.vm), Err(VmError::NotYet(_))));

    {
        let mut senses = rt.senses().borrow_mut();
        assert!(matches!(senses.exposure(&mut w.vm, w.ai_pawn, w.player_pawn), Err(VmError::NotYet(_))));
        assert!(matches!(senses.targetables(&mut w.vm), Err(VmError::NotYet(_))));
        assert!(matches!(senses.is_registered(&mut w.vm, w.player_pawn), Err(VmError::NotYet(_))));
        assert!(matches!(senses.can_be_targeted(&mut w.vm, w.player_pawn), Err(VmError::NotYet(_))));
        assert!(matches!(senses.target_geometry(&w.vm, w.ai_pawn, w.player_pawn), Err(VmError::NotYet(_))));
        assert!(matches!(senses.in_view_cone(&w.vm, w.ai_pawn, w.player_pawn, 0.0), Err(VmError::NotYet(_))));
        assert!(matches!(senses.has_line_of_sight(&w.vm, w.ai_pawn, w.player_pawn), Err(VmError::NotYet(_))));
    }

    assert_eq!(marks(&w.vm), entry, "Reference refusals must be strictly write-free and load-free");
}

#[test]
fn strict_validation_refuses_non_finite_and_partial_writes_are_tagged() {
    let floor = box_brush([-100.0, -100.0, -100.0], [400.0, 400.0, 0.0]);
    let mut w = toy_world(ParityMode::Off);
    let mut rt = HostAiRuntime::new(Rc::new(CollisionWorld::new(vec![floor])), Rc::new(strip_nav_map()));
    let params = PawnMoveParams::new(22.0, 80.0, 200.0).unwrap();
    rt.register_ai_pawn(AiPawnRegistration::new(w.ai_pawn, params)).unwrap();

    // Non-finite Location is refused write-free.
    set(&mut w.vm, w.ai_pawn, "Location", vec3_val(w.vector, [f32::NAN, 50.0, 80.0])).unwrap();
    let entry = marks(&w.vm);
    assert!(matches!(
        rt.senses().borrow_mut().exposure(&mut w.vm, w.ai_pawn, w.player_pawn),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(rt.step_pawn_locomotion(&mut w.vm, w.ai_pawn, 0.1), Err(VmError::Script { .. })));
    assert!(matches!(rt.step_pawn_locomotion(&mut w.vm, w.ai_pawn, -0.1), Err(VmError::Script { .. })));
    assert!(matches!(rt.step_pawn_locomotion(&mut w.vm, w.ai_pawn, f64::NAN), Err(VmError::Script { .. })));
    assert_eq!(marks(&w.vm), entry);

    // Non-finite host inputs are rejected by typed AiHostError.
    assert!(matches!(PawnMoveParams::new(f64::NAN, 80.0, 200.0), Err(AiHostError::InvalidInput(_))));
    assert!(matches!(PawnMoveParams::new(22.0, 0.0, 200.0), Err(AiHostError::InvalidInput(_))));
    assert!(matches!(PawnMoveParams::new(22.0, 80.0, -5.0), Err(AiHostError::InvalidInput(_))));
    assert!(matches!(
        rt.senses().borrow().line_of_sight([f64::INFINITY, 0.0, 0.0], [0.0; 3]),
        Err(AiHostError::InvalidInput(_))
    ));
    assert!(matches!(
        rt.senses().borrow().in_view_cone(&w.vm, w.ai_pawn, w.player_pawn, f32::NAN),
        Err(VmError::Script { .. })
    ));

    // Non-scalar property (array_dim != 1) is strictly refused write-free.
    let core_obj = w.vm.find_class("Core.Object").unwrap();
    let mut bad_eye_decl = decl(&mut w.vm, "BaseEyeHeight", PropKind::Float);
    bad_eye_decl.array_dim = 2;
    let loc_decl = decl(&mut w.vm, "Location", PropKind::Struct(w.vector));
    let bad_class = w
        .vm
        .space
        .classes
        .define("Toy.BadEyePawn", Some(core_obj), vec![loc_decl, bad_eye_decl])
        .unwrap();
    let bad_pawn = make_obj(&mut w.vm, bad_class, "BadEyePawn");
    set(&mut w.vm, bad_pawn, "Location", vec3_val(w.vector, [50.0, 50.0, 80.0])).unwrap();
    let entry_bad = marks(&w.vm);
    assert!(matches!(
        rt.senses().borrow_mut().exposure(&mut w.vm, bad_pawn, w.player_pawn),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks(&w.vm), entry_bad);

    // Partial-writes prefix when pawn 1 moves and pawn 2 is short-slotted (unloaded) in step_all.
    set(&mut w.vm, w.ai_pawn, "Location", vec3_val(w.vector, [50.0, 50.0, 80.0])).unwrap();
    assert!(rt.request_path(&w.vm, w.ai_pawn, [250.0, 50.0, 0.0]).unwrap());

    let short_pawn = make_obj(&mut w.vm, w.pawn_class, "ShortPawn");
    w.vm.space.heap.get_mut(short_pawn).unwrap().slots.clear();
    rt.register_ai_pawn(AiPawnRegistration::new(short_pawn, params)).unwrap();

    let err = rt.step_locomotion(&mut w.vm, 0.1).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert!(
                n.to_string().starts_with("stopped after partial writes: "),
                "expected partial-writes prefix, got: {n}"
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }

    // sync_destroyed prunes actors flagged bDeleteMe from senses, follower, and locomotion.
    set(&mut w.vm, w.ai_pawn, "bDeleteMe", Value::Bool(true)).unwrap();
    rt.unregister_actor(short_pawn);
    assert_eq!(rt.sync_destroyed(&w.vm).unwrap(), 1);
    assert!(rt.senses().borrow().registered_actors().is_empty());
    assert!(rt.follower().registered_pawns().is_empty());
    assert!(rt.locomotion().borrow().path_of(w.ai_pawn).is_none());
}

// ---------------------------------------------------------------------------------------------------------------
// Wave B Lane WB-1: WorldEncounterDirector Wall Collision, Floor Snapping, LOS Gating,
// Parabolic Bullymong Boulders, Phaselock Freeze/Lift, Converge Pull & Knockback Impulses
// (Synthetic fixtures only, AGENTS.md rule 9; host physics/AI tuning is UNVERIFIED in game.)
// ---------------------------------------------------------------------------------------------------------------

fn synth_spawn(id: &str, location: [f64; 3], archetype: WorldEnemyKind) -> WorldEnemySpawnPoint {
    WorldEnemySpawnPoint {
        id: id.to_string(),
        level_name: "SynthArena_P".to_string(),
        location,
        yaw_deg: 0.0,
        archetype,
        is_boss: archetype.is_boss(),
        den_radius_uu: 120.0,
        max_active: 1,
        respawn_delay_sec: 120.0,
        blueprint: None,
    }
}

#[test]
fn world_enemy_wall_collision_stops_slides_and_snaps_to_floor_and_stairs() {
    let floor = box_brush([-1000.0, -1000.0, -100.0], [1000.0, 1000.0, 0.0]);
    let (psycho_r, psycho_hh) = WorldEnemyKind::PsychoMelee.collision_cylinder_uu();

    // 1. Head-on solid waist-high wall (`z = 0..100` so eye at `z = 144` still sees player over it):
    //    enemy spawns at `z = 0.0` (floor surface), snaps to grounded centre `~80`, walks toward wall at `x = 240`,
    //    and stops cleanly outside `240 - radius` without phasing through.
    let low_wall = box_brush([240.0, -250.0, 0.0], [300.0, 250.0, 100.0]);
    let head_on_world = CollisionWorld::new(vec![floor.clone(), low_wall]);
    let mut dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.wall_stop", [100.0, 0.0, 0.0], WorldEnemyKind::PsychoMelee)],
        101,
    );
    let r0 = dir.step_with_collision([600.0, 0.0, 80.0], 0.05, Some(&head_on_world));
    let eid = r0.spawned_ids[0];
    let spawned = dir.enemy(eid).unwrap();
    assert!(
        (spawned.location[2] - psycho_hh).abs() < 1.0,
        "spawned enemy must snap onto floor surface + half_height, got {:?}",
        spawned.location
    );
    for _ in 0..40 {
        dir.step_with_collision([600.0, 0.0, 80.0], 0.05, Some(&head_on_world));
    }
    let stopped = dir.enemy(eid).unwrap();
    assert!(
        stopped.location[0] > 150.0,
        "enemy should advance toward wall before stopping, got {:?}",
        stopped.location
    );
    assert!(
        stopped.location[0] <= 240.0 - psycho_r + 0.5,
        "enemy must never phase through solid wall at x=240 (radius {:?}), got {:?}",
        psycho_r,
        stopped.location
    );
    assert!(
        (stopped.location[2] - psycho_hh).abs() < 1.0,
        "grounded enemy must stay seated on floor z=0, got {:?}",
        stopped.location
    );

    // 2. Diagonal approach against a solid wall slides smoothly along the wall normal (+Y) without penetration.
    let slide_wall = box_brush([260.0, -400.0, 0.0], [320.0, 500.0, 100.0]);
    let slide_world = CollisionWorld::new(vec![floor.clone(), slide_wall]);
    let mut slide_dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.wall_slide", [160.0, 0.0, psycho_hh], WorldEnemyKind::PsychoMelee)],
        102,
    );
    let r_slide = slide_dir.step_with_collision([520.0, 420.0, 80.0], 0.05, Some(&slide_world));
    let sid = r_slide.spawned_ids[0];
    for _ in 0..35 {
        slide_dir.step_with_collision([520.0, 420.0, 80.0], 0.05, Some(&slide_world));
    }
    let slid = slide_dir.enemy(sid).unwrap();
    assert!(
        slid.location[0] <= 260.0 - psycho_r + 0.5,
        "sliding enemy must stay outside wall x=260, got {:?}",
        slid.location
    );
    assert!(
        slid.location[1] > 140.0,
        "enemy moving diagonally into wall must slide along +Y, got {:?}",
        slid.location
    );

    // 3. Walkable stair step (24 uu <= AI_MAX_STEP_HEIGHT_UU) lifts enemy smoothly onto upper platform.
    let step_brush = box_brush([200.0, -250.0, 0.0], [500.0, 250.0, 24.0]);
    let stair_world = CollisionWorld::new(vec![floor.clone(), step_brush]);
    let mut stair_dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.stair", [100.0, 0.0, psycho_hh], WorldEnemyKind::PsychoMelee)],
        103,
    );
    let r_st = stair_dir.step_with_collision([420.0, 0.0, 104.0], 0.05, Some(&stair_world));
    let st_id = r_st.spawned_ids[0];
    for _ in 0..30 {
        stair_dir.step_with_collision([420.0, 0.0, 104.0], 0.05, Some(&stair_world));
    }
    let climbed = stair_dir.enemy(st_id).unwrap();
    assert!(
        climbed.location[0] > 240.0,
        "enemy should climb over 24 uu step onto platform, got {:?}",
        climbed.location
    );
    assert!(
        (climbed.location[2] - (24.0 + psycho_hh)).abs() < 1.5,
        "enemy on 24 uu step should ground at z ~ {:?}, got {:?}",
        24.0 + psycho_hh,
        climbed.location
    );

    // 4. Walkable sloped ramp built from triangle brushes keeps enemy grounded as it climbs.
    let ramp_a = Brush::from_triangle([150.0, -200.0, 0.0], [380.0, -200.0, 60.0], [380.0, 200.0, 60.0], 10).unwrap();
    let ramp_b = Brush::from_triangle([150.0, -200.0, 0.0], [380.0, 200.0, 60.0], [150.0, 200.0, 0.0], 11).unwrap();
    let upper = box_brush([380.0, -200.0, 0.0], [700.0, 200.0, 60.0]);
    let ramp_world = CollisionWorld::new(vec![floor, ramp_a, ramp_b, upper]);
    let mut ramp_dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.ramp", [100.0, 0.0, psycho_hh], WorldEnemyKind::PsychoMelee)],
        104,
    );
    let r_rmp = ramp_dir.step_with_collision([520.0, 0.0, 140.0], 0.05, Some(&ramp_world));
    let rid = r_rmp.spawned_ids[0];
    for _ in 0..45 {
        ramp_dir.step_with_collision([520.0, 0.0, 140.0], 0.05, Some(&ramp_world));
    }
    let on_ramp = ramp_dir.enemy(rid).unwrap();
    assert!(
        on_ramp.location[0] > 300.0 && on_ramp.location[2] > psycho_hh + 35.0,
        "enemy walking up sloped ramp must climb and stay grounded, got {:?}",
        on_ramp.location
    );
}

#[test]
fn world_enemy_los_gating_suppresses_ranged_and_boulder_shots_behind_solid_walls() {
    let floor = box_brush([-1000.0, -1000.0, -100.0], [1200.0, 1000.0, 0.0]);
    let tall_wall = box_brush([350.0, -350.0, 0.0], [400.0, 350.0, 320.0]);
    let walled_world = CollisionWorld::new(vec![floor.clone(), tall_wall]);
    let open_world = CollisionWorld::new(vec![floor.clone()]);
    let (marauder_r, _) = WorldEnemyKind::MarauderRanged.collision_cylinder_uu();

    // 1. Solid wall between Marauder and player suppresses ranged firing completely.
    let mut dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.los_marauder", [100.0, 0.0, 80.0], WorldEnemyKind::MarauderRanged)],
        201,
    );
    let r_init = dir.step_with_collision([750.0, 0.0, 80.0], 0.1, Some(&walled_world));
    let mid = r_init.spawned_ids[0];
    let mut blocked_shots = 0usize;
    for _ in 0..20 {
        let rep = dir.step_with_collision([750.0, 0.0, 80.0], 0.1, Some(&walled_world));
        blocked_shots += rep.projectiles.len();
    }
    assert_eq!(blocked_shots, 0, "solid wall must suppress all ranged shots");
    assert!(!dir.enemy(mid).unwrap().has_los_to_player);

    // 2. Removing wall restores LOS and allows Marauder to acquire and fire ranged projectiles.
    let mut open_shots = 0usize;
    for _ in 0..15 {
        let rep = dir.step_with_collision([750.0, 0.0, 80.0], 0.1, Some(&open_world));
        open_shots += rep.projectiles.len();
    }
    assert!(open_shots > 0, "removing blocking wall must allow Marauder to fire");
    assert!(dir.enemy(mid).unwrap().has_los_to_player);
    assert_eq!(dir.enemy(mid).unwrap().state, WorldEnemyAiState::StrafeCover);

    // 3. Re-inserting solid wall mid-fight suppresses firing while Marauder advances/flanks toward
    //    last known player position without phasing through the wall.
    let pos_before_occlude = dir.enemy(mid).unwrap().location;
    let mut reblocked_shots = 0usize;
    for _ in 0..15 {
        let rep = dir.step_with_collision([750.0, 0.0, 80.0], 0.1, Some(&walled_world));
        reblocked_shots += rep.projectiles.len();
    }
    let pos_after_occlude = dir.enemy(mid).unwrap().location;
    assert_eq!(reblocked_shots, 0, "re-occluded active Marauder must suppress ranged fire");
    assert!(
        dist_2d(pos_before_occlude, pos_after_occlude) > 20.0,
        "occluded Marauder should advance/flank toward last known player position"
    );
    assert!(
        pos_after_occlude[0] <= 350.0 - marauder_r + 0.5,
        "flanking Marauder must stay outside solid wall x=350, got {:?}",
        pos_after_occlude
    );

    // 4. Zero-thickness triangle wall (`Brush::from_triangle`) also blocks LOS cleanly.
    let tri_a = Brush::from_triangle([360.0, -300.0, 0.0], [360.0, 300.0, 0.0], [360.0, 300.0, 300.0], 20).unwrap();
    let tri_b = Brush::from_triangle([360.0, -300.0, 0.0], [360.0, 300.0, 300.0], [360.0, -300.0, 300.0], 21).unwrap();
    let tri_wall_world = CollisionWorld::new(vec![floor, tri_a, tri_b]);
    assert!(
        !has_line_of_sight_world(&tri_wall_world, [100.0, 0.0, 144.0], [750.0, 0.0, 150.0]),
        "zero-thickness triangle wall must occlude AI LOS"
    );
    assert!(
        has_line_of_sight_world(&open_world, [100.0, 0.0, 144.0], [750.0, 0.0, 150.0]),
        "unobstructed segment must report clear AI LOS"
    );

    // 5. Bullymong / Knuckle Dragger boulder throws are also suppressed behind solid walls and fire once clear.
    let mut kd_dir = WorldEncounterDirector::new(
        vec![synth_spawn(
            "synth.los_kd",
            [100.0, 0.0, 100.0],
            WorldEnemyKind::BossKnuckleDragger,
        )],
        202,
    );
    let kd_init = kd_dir.step_with_collision([850.0, 0.0, 80.0], 0.1, Some(&walled_world));
    let kd_id = kd_init.spawned_ids[0];
    let _ = kd_dir.apply_damage(kd_id, 10.0, None); // provoke even behind wall
    let mut kd_blocked_boulders = 0usize;
    for _ in 0..10 {
        let rep = kd_dir.step_with_collision([850.0, 0.0, 80.0], 0.1, Some(&walled_world));
        kd_blocked_boulders += rep.projectiles.len();
    }
    assert_eq!(kd_blocked_boulders, 0, "solid wall must suppress Knuckle Dragger boulder throws");

    let mut kd_open_boulders = 0usize;
    for _ in 0..10 {
        let rep = kd_dir.step_with_collision([850.0, 0.0, 80.0], 0.1, Some(&open_world));
        kd_open_boulders += rep.projectiles.iter().filter(|p| p.is_ballistic).count();
    }
    assert!(kd_open_boulders > 0, "removing wall must allow Knuckle Dragger to throw parabolic boulders");
}

#[test]
fn parabolic_boulder_trajectory_solves_exact_landing_target_under_gravity() {
    // 1. Direct mathematical verification across short, medium, long (clamped), uphill, and downhill throws.
    let g = f64::from(BOULDER_GRAVITY_UU_S2);
    let speed = f64::from(BOULDER_NOMINAL_SPEED_UU_S);
    let cases = [
        ([0.0, 0.0, 140.0], [200.0, 0.0, 128.0], 0.35),        // short -> clamped to min T = 0.35
        ([100.0, -50.0, 160.0], [1000.0, 150.0, 128.0], 1.02), // medium -> unclamped T
        ([0.0, 0.0, 140.0], [2400.0, 0.0, 140.0], 1.80),       // long -> clamped to max T = 1.8
        ([0.0, 0.0, 100.0], [700.0, 300.0, 280.0], 0.87),      // uphill throw
        ([0.0, 0.0, 320.0], [800.0, -200.0, 120.0], 0.94),     // downhill throw
    ];
    for (origin, target, approx_t) in cases {
        let (vel, t) = solve_ballistic_velocity(origin, target, speed, g).expect("valid ballistic solution");
        assert!(
            t >= f64::from(BOULDER_MIN_FLIGHT_TIME_SEC) - 1e-9
                && t <= f64::from(BOULDER_MAX_FLIGHT_TIME_SEC) + 1e-9,
            "flight time {:?} out of [0.35, 1.8]",
            t
        );
        assert!((t - approx_t).abs() < 0.05, "unexpected flight time {:?} vs {:?}", t, approx_t);

        // Exact parabolic landing check: p(T) = origin + v * T - [0, 0, 0.5 * g * T^2] == target.
        let land_x = origin[0] + vel[0] * t;
        let land_y = origin[1] + vel[1] * t;
        let land_z = origin[2] + vel[2] * t - 0.5 * g * t * t;
        assert!((land_x - target[0]).abs() < 1e-6, "land_x {:?} != {:?}", land_x, target[0]);
        assert!((land_y - target[1]).abs() < 1e-6, "land_y {:?} != {:?}", land_y, target[1]);
        assert!((land_z - target[2]).abs() < 1e-6, "land_z {:?} != {:?}", land_z, target[2]);

        // Midpoint apex lift above straight chord equals (1/8) * g * T^2 > 0.
        let t_mid = 0.5 * t;
        let z_mid = origin[2] + vel[2] * t_mid - 0.5 * g * t_mid * t_mid;
        let chord_mid = 0.5 * (origin[2] + target[2]);
        let expected_lift = 0.125 * g * t * t;
        assert!(
            ((z_mid - chord_mid) - expected_lift).abs() < 1e-6,
            "parabolic arc midpoint lift mismatch: {:?} vs {:?}",
            z_mid - chord_mid,
            expected_lift
        );
    }

    // Invalid inputs rejected cleanly.
    assert!(solve_ballistic_velocity([f64::NAN, 0.0, 0.0], [500.0, 0.0, 0.0], speed, g).is_none());
    assert!(solve_ballistic_velocity([0.0; 3], [500.0, 0.0, 0.0], 0.0, g).is_none());
    assert!(solve_ballistic_velocity([0.0; 3], [500.0, 0.0, 0.0], speed, -10.0).is_none());
    assert!(solve_ballistic_velocity([10.0, 20.0, 30.0], [10.0, 20.0, 30.0], speed, g).is_none());

    // 2. Live WorldEncounterDirector BullymongAdult emits a parabolic EnemyProjectileShot that lands on target.
    let floor = box_brush([-1000.0, -1000.0, -100.0], [1600.0, 1000.0, 0.0]);
    let open_world = CollisionWorld::new(vec![floor]);
    let player_loc = [950.0, 0.0, 80.0];
    let mut dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.boulder_bm", [100.0, 0.0, 76.0], WorldEnemyKind::BullymongAdult)],
        301,
    );
    let mut boulder: Option<EnemyProjectileShot> = None;
    for _ in 0..10 {
        let rep = dir.step_with_collision(player_loc, 0.1, Some(&open_world));
        if let Some(shot) = rep.projectiles.into_iter().find(|p| p.is_ballistic) {
            boulder = Some(shot);
            break;
        }
    }
    let shot = boulder.expect("BullymongAdult at mid-range must emit parabolic boulder shot");
    assert!(shot.is_ballistic);
    assert_eq!(shot.gravity_uu_s2, BOULDER_GRAVITY_UU_S2);
    assert!(shot.flight_time_sec >= BOULDER_MIN_FLIGHT_TIME_SEC && shot.flight_time_sec <= BOULDER_MAX_FLIGHT_TIME_SEC);
    assert!(shot.initial_velocity[2] > 0.0, "boulder must launch upward with apex lift: {:?}", shot.initial_velocity);

    // Direction is unit length and direction * speed_uu matches initial_velocity.
    let dir_len = sqrt_f64(
        f64::from(shot.direction[0]) * f64::from(shot.direction[0])
            + f64::from(shot.direction[1]) * f64::from(shot.direction[1])
            + f64::from(shot.direction[2]) * f64::from(shot.direction[2]),
    );
    assert!((dir_len - 1.0).abs() < 1e-4, "direction must be normalized, got {:?}", dir_len);
    for axis in 0..3 {
        let rebuilt = shot.direction[axis] * shot.speed_uu;
        assert!(
            (rebuilt - shot.initial_velocity[axis]).abs() < 0.25,
            "direction * speed_uu {:?} must match initial_velocity {:?}",
            rebuilt,
            shot.initial_velocity[axis]
        );
    }

    // Integrating emitted initial_velocity under emitted gravity_uu_s2 lands at player aim target.
    let t = f64::from(shot.flight_time_sec);
    let g_shot = f64::from(shot.gravity_uu_s2);
    let land = [
        f64::from(shot.origin[0]) + f64::from(shot.initial_velocity[0]) * t,
        f64::from(shot.origin[1]) + f64::from(shot.initial_velocity[1]) * t,
        f64::from(shot.origin[2]) + f64::from(shot.initial_velocity[2]) * t - 0.5 * g_shot * t * t,
    ];
    let expected_aim = [player_loc[0], player_loc[1], player_loc[2] + 48.0];
    assert!(
        dist_3d(land, expected_aim) < 0.5,
        "emitted boulder trajectory must land on player aim target {:?}, landed at {:?}",
        expected_aim,
        land
    );
}

#[test]
fn phaselock_freezes_attacks_lifts_enemy_and_returns_to_ground_on_expiry() {
    let floor = box_brush([-1000.0, -1000.0, -100.0], [1000.0, 1000.0, 0.0]);
    let open_world = CollisionWorld::new(vec![floor.clone()]);
    let player_loc = [0.0, 0.0, 80.0];

    let mut dir = WorldEncounterDirector::new(
        vec![
            synth_spawn("synth.pl_marauder", [500.0, 0.0, 80.0], WorldEnemyKind::MarauderRanged),
            synth_spawn("synth.pl_psycho", [220.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
        ],
        401,
    );
    let init = dir.step_with_collision(player_loc, 0.05, Some(&open_world));
    let marauder_id = init.spawned_ids[0];
    let psycho_id = init.spawned_ids[1];
    assert_eq!(dir.active_phaselock_target(), None);
    assert!(!dir.is_phaselocked(marauder_id));

    // Invalid Phaselock calls are rejected cleanly.
    assert!(!dir.apply_phaselock(marauder_id, 0.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    assert!(!dir.apply_phaselock(marauder_id, -1.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    assert!(!dir.apply_phaselock(marauder_id, 2.0, -10.0));
    assert!(!dir.apply_phaselock(marauder_id, f32::NAN, 140.0));
    assert!(!dir.apply_phaselock(999_999, 2.0, 140.0));

    let pre_loc = dir.enemy(marauder_id).unwrap().location;
    assert!(dir.apply_phaselock(marauder_id, 1.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    assert!(dir.is_phaselocked(marauder_id));
    assert!(!dir.is_phaselocked(psycho_id));
    assert_eq!(dir.active_phaselock_target(), Some(marauder_id));

    // Step 0.8 s while Phaselock is active: Marauder emits zero shots, zero XY drift, and smoothly lifts +140 uu.
    let mut prev_z = pre_loc[2];
    for step_idx in 0..8 {
        let rep = dir.step_with_collision(player_loc, 0.1, Some(&open_world));
        assert!(
            rep.projectiles.iter().all(|p| p.attacker_id != marauder_id),
            "Phaselocked Marauder must not fire projectiles"
        );
        let m = dir.enemy(marauder_id).unwrap();
        assert!(
            (m.location[0] - pre_loc[0]).abs() < 1e-6 && (m.location[1] - pre_loc[1]).abs() < 1e-6,
            "Phaselocked enemy must freeze horizontal locomotion: {:?} vs {:?}",
            m.location,
            pre_loc
        );
        assert!(
            m.location[2] >= prev_z - 1e-6,
            "Phaselock lift Z must monotonically rise/hold (step {:?}): {:?} -> {:?}",
            step_idx,
            prev_z,
            m.location[2]
        );
        prev_z = m.location[2];
    }
    let lifted = dir.enemy(marauder_id).unwrap();
    assert!(
        (lifted.location[2] - (pre_loc[2] + DEFAULT_PHASELOCK_HOVER_LIFT_UU)).abs() < 1.0,
        "Phaselock must lift enemy to base_z + 140 uu (expected {:?}), got {:?}",
        pre_loc[2] + DEFAULT_PHASELOCK_HOVER_LIFT_UU,
        lifted.location[2]
    );

    // Step past 1.0 s duration and allow gravity descent back onto floor.
    let mut resumed_shots = 0usize;
    for _ in 0..25 {
        let rep = dir.step_with_collision(player_loc, 0.1, Some(&open_world));
        resumed_shots += rep.projectiles.iter().filter(|p| p.attacker_id == marauder_id).count();
    }
    assert!(!dir.is_phaselocked(marauder_id));
    assert_eq!(dir.active_phaselock_target(), None);
    let landed = dir.enemy(marauder_id).unwrap();
    assert!(
        (landed.location[2] - pre_loc[2]).abs() < 1.0 && !landed.airborne,
        "expired Phaselock must drop enemy cleanly back to ground {:?}, got {:?} (airborne={:?})",
        pre_loc[2],
        landed.location[2],
        landed.airborne
    );
    assert!(resumed_shots > 0, "enemy must resume attacks after Phaselock expires");

    // Ceiling clamp & early cancel_phaselock check.
    let low_ceiling = box_brush([-1000.0, -1000.0, 220.0], [1000.0, 1000.0, 260.0]);
    let roofed_world = CollisionWorld::new(vec![floor, low_ceiling]);
    let (_, marauder_hh) = WorldEnemyKind::MarauderRanged.collision_cylinder_uu();
    assert!(dir.apply_phaselock(marauder_id, 3.0, 200.0));
    for _ in 0..6 {
        dir.step_with_collision(player_loc, 0.1, Some(&roofed_world));
    }
    let capped = dir.enemy(marauder_id).unwrap();
    assert!(
        capped.location[2] <= 220.0 - marauder_hh + 0.5,
        "Phaselock lift must not shove enemy through ceiling at z=220, got {:?}",
        capped.location
    );
    assert!(dir.cancel_phaselock(marauder_id));
    assert!(!dir.is_phaselocked(marauder_id));
    assert_eq!(dir.active_phaselock_target(), None);
}

#[test]
fn converge_pulls_nearby_non_phaselocked_enemies_inward_without_wall_penetration() {
    let floor = box_brush([-1200.0, -1000.0, -100.0], [1200.0, 1000.0, 0.0]);
    let wall = box_brush([180.0, -350.0, 0.0], [220.0, 350.0, 300.0]);
    let world = CollisionWorld::new(vec![floor, wall]);
    let (psycho_r, _) = WorldEnemyKind::PsychoMelee.collision_cylinder_uu();

    let mut dir = WorldEncounterDirector::new(
        vec![
            synth_spawn("synth.conv_locked", [0.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
            synth_spawn("synth.conv_clear", [-400.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
            synth_spawn("synth.conv_behind_wall", [380.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
            synth_spawn("synth.conv_far", [-950.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
        ],
        501,
    );
    let init = dir.step_with_collision([0.0, 600.0, 80.0], 0.01, Some(&world));
    let locked_id = init.spawned_ids[0];
    let clear_id = init.spawned_ids[1];
    let behind_wall_id = init.spawned_ids[2];
    let far_id = init.spawned_ids[3];

    assert!(dir.apply_phaselock(locked_id, 4.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    let locked_before = dir.enemy(locked_id).unwrap().location;
    let clear_before = dir.enemy(clear_id).unwrap().location;
    let behind_before = dir.enemy(behind_wall_id).unwrap().location;
    let far_before = dir.enemy(far_id).unwrap().location;

    let pulled = dir.apply_converge_pull([0.0, 0.0, 80.0], 650.0, 0.75, Some(&world));
    assert!(!pulled.contains(&locked_id), "Phaselocked target itself must not be displaced by Converge");
    assert!(pulled.contains(&clear_id), "clear nearby enemy must be pulled by Converge");
    assert!(pulled.contains(&behind_wall_id), "enemy on far side of wall should pull up to wall surface");
    assert!(!pulled.contains(&far_id), "enemy beyond radius must not be pulled by Converge");

    let locked_after = dir.enemy(locked_id).unwrap().location;
    let clear_after = dir.enemy(clear_id).unwrap().location;
    let behind_after = dir.enemy(behind_wall_id).unwrap().location;
    let far_after = dir.enemy(far_id).unwrap().location;

    assert_eq!(locked_after, locked_before);
    assert_eq!(far_after, far_before);
    assert!(
        clear_after[0] > clear_before[0] + 200.0 && clear_after[0] <= -CONVERGE_MIN_STANDOFF_UU + 1.0,
        "clear enemy should pull cleanly inward toward center without overshooting standoff: {:?} -> {:?}",
        clear_before,
        clear_after
    );
    assert!(
        behind_after[0] < behind_before[0] && behind_after[0] >= 220.0 + psycho_r - 0.5,
        "enemy behind solid wall x=180..220 must stop cleanly on wall face (radius {:?}), got {:?}",
        psycho_r,
        behind_after
    );
}

#[test]
fn knockback_impulse_and_radial_blast_displace_respect_walls_and_decay_cleanly() {
    let floor = box_brush([-1200.0, -1000.0, -100.0], [1200.0, 1000.0, 0.0]);
    let wall = box_brush([500.0, -350.0, 0.0], [550.0, 350.0, 300.0]);
    let world = CollisionWorld::new(vec![floor, wall]);
    let (psycho_r, psycho_hh) = WorldEnemyKind::PsychoMelee.collision_cylinder_uu();

    // 1. Directional knockback impulse with upward pop displaces enemy, respects gravity landing, and decays cleanly to 0.
    //    Keep player within activation range (2400) but outside aggro range (200) so pure knockback kinematics are isolated.
    let mut dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.kb_open", [100.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee)],
        601,
    )
    .with_ranges(2400.0, 200.0, 3600.0);
    let far_player = [-1500.0, 0.0, 80.0];
    let init = dir.step_with_collision(far_player, 0.01, Some(&world));
    let eid = init.spawned_ids[0];
    let start_loc = dir.enemy(eid).unwrap().location;

    assert!(dir.apply_knockback_impulse(eid, [720.0, 0.0, 220.0]));
    assert!(!dir.apply_knockback_impulse(eid, [f64::NAN, 0.0, 0.0]));
    assert!(!dir.apply_knockback_impulse(eid, [0.0, 0.0, 0.0]));

    let mut max_z = start_loc[2];
    let mut prev_vx = dir.enemy(eid).unwrap().knockback_velocity_uu_s[0];
    for _ in 0..30 {
        dir.step_with_collision(far_player, 0.05, Some(&world));
        let cur = dir.enemy(eid).unwrap();
        if cur.location[2] > max_z {
            max_z = cur.location[2];
        }
        assert!(
            cur.knockback_velocity_uu_s[0] <= prev_vx + 1e-9,
            "horizontal knockback velocity must decay monotonically: {:?} -> {:?}",
            prev_vx,
            cur.knockback_velocity_uu_s[0]
        );
        prev_vx = cur.knockback_velocity_uu_s[0];
    }
    let after = dir.enemy(eid).unwrap();
    assert!(
        after.location[0] > start_loc[0] + 80.0,
        "knockback impulse must displace enemy along +X: {:?} -> {:?}",
        start_loc,
        after.location
    );
    assert!(
        max_z > start_loc[2] + 15.0,
        "upward knockback impulse must lift enemy briefly before landing (max_z={:?})",
        max_z
    );
    assert!(
        (after.location[2] - psycho_hh).abs() < 1.0 && !after.airborne,
        "knocked enemy must land back on floor, got {:?} (airborne={:?})",
        after.location,
        after.airborne
    );
    assert_eq!(
        after.knockback_velocity_uu_s,
        [0.0, 0.0, 0.0],
        "knockback velocity must decay cleanly to zero"
    );

    // 2. Massive knockback toward wall at x=500 never pushes enemy inside or through wall.
    let mut wall_dir = WorldEncounterDirector::new(
        vec![synth_spawn("synth.kb_wall", [410.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee)],
        602,
    )
    .with_ranges(2400.0, 200.0, 3600.0);
    let winit = wall_dir.step_with_collision(far_player, 0.01, Some(&world));
    let wid = winit.spawned_ids[0];
    assert!(wall_dir.apply_knockback_impulse(wid, [2200.0, 0.0, 0.0]));
    for _ in 0..20 {
        wall_dir.step_with_collision(far_player, 0.05, Some(&world));
    }
    let wall_after = wall_dir.enemy(wid).unwrap();
    assert!(
        wall_after.location[0] > 410.0,
        "knockback should move enemy toward wall face before clamping: {:?}",
        wall_after.location
    );
    assert!(
        wall_after.location[0] <= 500.0 - psycho_r + 0.5,
        "wall-clamped knockback must never penetrate x=500 (radius {:?}), got {:?}",
        psycho_r,
        wall_after.location
    );

    // 3. Radial knockback pushes nearby enemies outward with distance falloff and skips phaselocked/out-of-range targets.
    let mut rad_dir = WorldEncounterDirector::new(
        vec![
            synth_spawn("synth.rad_near", [120.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
            synth_spawn("synth.rad_mid", [-320.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
            synth_spawn("synth.rad_locked", [0.0, 120.0, 80.0], WorldEnemyKind::PsychoMelee),
            synth_spawn("synth.rad_far", [-750.0, 0.0, 80.0], WorldEnemyKind::PsychoMelee),
        ],
        603,
    );
    let rinit = rad_dir.step_with_collision([-1800.0, 0.0, 80.0], 0.01, Some(&world));
    let near_id = rinit.spawned_ids[0];
    let mid_id = rinit.spawned_ids[1];
    let locked_id = rinit.spawned_ids[2];
    let far_id = rinit.spawned_ids[3];
    assert!(rad_dir.apply_phaselock(locked_id, 3.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));

    let affected = rad_dir.apply_radial_knockback([0.0, 0.0, 80.0], 500.0, 900.0);
    assert_eq!(affected, vec![near_id, mid_id]);
    let near_vx = rad_dir.enemy(near_id).unwrap().knockback_velocity_uu_s[0];
    let mid_vx = rad_dir.enemy(mid_id).unwrap().knockback_velocity_uu_s[0];
    assert!(near_vx > 0.0, "near enemy on +X must be knocked along +X: {:?}", near_vx);
    assert!(mid_vx < 0.0, "mid enemy on -X must be knocked along -X: {:?}", mid_vx);
    assert!(
        near_vx.abs() > mid_vx.abs(),
        "closer enemy must receive stronger radial knockback ({:?} vs {:?})",
        near_vx,
        mid_vx
    );
    assert_eq!(rad_dir.enemy(locked_id).unwrap().knockback_velocity_uu_s, [0.0, 0.0, 0.0]);
    assert_eq!(rad_dir.enemy(far_id).unwrap().knockback_velocity_uu_s, [0.0, 0.0, 0.0]);
}

#[test]
fn wave33_non_finite_leap_cryo_and_wwise_route_guards() {
    // 1. Non-finite Bl2FixedSpeedArc inputs clamp safely to finite defaults.
    let bad_arc = Bl2FixedSpeedArc {
        initial_velocity: [f64::NAN, f64::INFINITY, 0.0],
        flight_time_sec: f64::NAN,
        gravity_uu_s2: f64::NEG_INFINITY,
        custom_gravity_scale: 1.0,
        launch_angle_rad: 0.5,
        apex_height_above_origin_uu: 100.0,
    };
    let (vel, g, t) = clamp_leap_arc_to_physical_bounds([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], bad_arc);
    assert!(vel.iter().all(|c| c.is_finite()) && g.is_finite() && t.is_finite());
    assert!(g >= AI_GRAVITY_UU_S2 && t > 0.0);

    // 2. Bad Maw gatekeeper spec sanitizes non-finite anchor and creates boss + Merry Midgets.
    let spec = bad_maw_gatekeeper_encounter_spec([f64::NAN, 0.0, 0.0], 0);
    assert_eq!(spec.encounter_tag, "bad_maw_gatekeeper");
    assert_eq!(spec.initial_wave.len(), 4);
    assert!(spec.initial_wave.iter().all(|s| s.location.iter().all(|c| c.is_finite())));
    assert!(spec.initial_wave.iter().all(|s| s.level == 1));
    assert_eq!(spec.reinforcement_waves.len(), 1);

    // 3. NaN cryo slow factor never poisons effective_move_speed_uu.
    let mut dir = WorldEncounterDirector::new(vec![], 3301);
    let eid = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "synth_cryo_nan".to_string(),
                level_name: "Ice_P".to_string(),
                location: [0.0, 0.0, 0.0],
                yaw_deg: 0.0,
                archetype: WorldEnemyKind::PsychoMelee,
                level: 2,
                max_hp_override: Some(200.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bandit Psycho".to_string()),
                boss_id: None,
                encounter_tag: None,
                blueprint: None,
            },
            None,
        )
        .unwrap();
    let e = dir.enemy(eid).unwrap();
    assert!(e.effective_move_speed_uu().is_finite());
    assert!(e.effective_move_speed_uu() > 0.0);

    // 4. Clean-room Wwise bark routing metadata distinguishes boss vs standard voices.
    let boss_route = wwise_route_for_bark(
        EnemyBarkVoiceProfile::BossBadMaw,
        EnemyCombatBarkKind::BossPhaseShift,
        true,
    );
    assert_eq!(boss_route.wwise_bus, "bus_vo_boss");
    assert_eq!(boss_route.voice_bank_tag, "vo_boss_bad_maw");
    assert_eq!(boss_route.cue_id, "bark.boss_bad_maw.boss_phase_shift");
    assert_eq!(boss_route.max_audible_distance_uu, BOSS_BARK_MAX_DISTANCE_UU);
    assert!(boss_route.interrupt_lower_priority);
    assert!(boss_route.duck_ambient_db < 0.0);

    let std_route = wwise_route_for_bark(
        EnemyBarkVoiceProfile::BanditMidget,
        EnemyCombatBarkKind::TakingFire,
        false,
    );
    assert_eq!(std_route.wwise_bus, "bus_vo_enemy_combat");
    assert_eq!(std_route.voice_bank_tag, "vo_bandit_midget");
    assert_eq!(std_route.max_audible_distance_uu, STANDARD_BARK_MAX_DISTANCE_UU);
    assert!(!std_route.interrupt_lower_priority);

    // 5. resolve_enemy_stagger_window returns finite duration on qualifying hit and None when phaselocked.
    assert!(dir.resolve_stagger_window(eid, 50.0, EnemyHitImpactKind::CriticalHit).is_some());
    assert!(dir.resolve_stagger_window(eid, f32::NAN, EnemyHitImpactKind::CriticalHit).is_none());
    assert!(dir.apply_phaselock(eid, 2.0, DEFAULT_PHASELOCK_HOVER_LIFT_UU));
    assert!(dir.resolve_stagger_window(eid, 200.0, EnemyHitImpactKind::ExplosiveHeavy).is_none());
}
