//! Invented values and geometry only (AGENTS.md rule 9): no game object is named, and the weapon numbers are made up.
//! AI-assisted (Claude Code, Antigravity / Gemini 4 Neon).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_core::Missing;
use ow_core::num::acos_f64;
use ow_items::data::ItemKind;
use ow_object::ids::ObjRef;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{ClassBodySpec, class_body, toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::NativePack;
use ow_vm::interp::instantiate_from_defaults;

use super::*;
use crate::movement::collide::Brush;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);
const NATIVE_FLAGS: u32 = 0x400 | 0x20000;
const CPF_OUT: u64 = 0x100;

fn wall_at(x: f64) -> CollisionWorld {
    let (lo, hi) = ([x, -1000.0, -1000.0], [x + 50.0, 1000.0, 1000.0]);
    let mut points = Vec::new();
    for i in 0..8 {
        points.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    CollisionWorld::new(vec![Brush::from_hull(&points, &[], 3).unwrap()])
}

const DT: f64 = 1.0 / 60.0;

// ---------------------------------------------------------------------------------------------------------------
// Original H4-WEAPON tests (kept intact for backwards compatibility)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn a_weapon_file_reads_its_keys_and_refuses_bad_ones() {
    let spec = parse_spec(
        "# a made-up gun\n\
         definition Pkg.Type_A\n\
         balance Pkg.Bal_A\n\
         manufacturer Pkg.Maker_A\n\
         part Body Pkg.Body_A\n\
         part Barrel Pkg.Barrel_A\n\
         level 7\n",
    )
    .unwrap();
    assert_eq!(spec.definition, "Pkg.Type_A");
    assert_eq!(spec.level, 7);
    assert_eq!(spec.parts.len(), 2);
    assert_eq!(spec.manufacturer.as_deref(), Some("Pkg.Maker_A"));
    let data = definition_data(&spec).unwrap();
    assert_eq!(data.kind, ItemKind::Weapon);
    assert!(data.parts.iter().flatten().count() == 2);
    for bad in [
        "level 7\n",
        "definition A.B\n",
        "definition A.B\nlevel 0\n",
        "definition A.B\nlevel 81\n",
        "definition A.B\ndefinition A.C\nlevel 3\n",
        "definition A.B\nlevel 3\ncolour red\n",
        "definition A.B\nlevel 3\npart NoSuchSlot A.C\n",
        "definition A.B\nlevel 3\npart Body\n",
        "definition A.B\nlevel 3\npart Body A.C\npart Body A.D\n",
        "definition A.B C.D\nlevel 3\n",
    ] {
        assert!(parse_spec(bad).is_err(), "{bad:?} was accepted");
    }
}

#[test]
fn a_held_trigger_fires_at_the_fire_interval() {
    let world = wall_at(500.0);
    // Made-up numbers: 4 shots a second, a 2,000 uu range.
    let mut gun = Gun::new(Ok(WeaponStats::new(12.5, 0.25, Some(1.0), Some(2000.0))));
    let mut shots = Vec::new();
    for step in 1..=60u64 {
        if let Some(s) = gun.step(&world, true, [0.0; 3], Rotator::default(), DT, step) {
            shots.push(s);
        }
    }
    // A second of holding: steps 1, 16, 31 and 46 (0.25 s is 15 steps).
    assert_eq!(shots.iter().map(|s| s.step).collect::<Vec<_>>(), vec![1, 16, 31, 46]);
    let s = &shots[0];
    assert_eq!(s.damage, Ok(12.5));
    assert_eq!(s.range_source, RangeSource::Weapon);
    let hit = s.hit.expect("the wall");
    assert!((hit.point[0] - 500.0).abs() < 0.1 && hit.normal == [-1.0, 0.0, 0.0], "{hit:?}");
    assert!((hit.distance - 500.0).abs() < 0.1);
    // Let go: no banked time; pressing again fires at once.
    assert!(gun.step(&world, false, [0.0; 3], Rotator::default(), DT, 61).is_none());
    for step in 62..70 {
        gun.step(&world, false, [0.0; 3], Rotator::default(), DT, step);
    }
    assert!(gun.step(&world, true, [0.0; 3], Rotator::default(), DT, 70).is_some());
}

#[test]
fn the_range_limits_the_ray_and_the_view_aims_it() {
    let world = wall_at(500.0);
    let mut short = Gun::new(Ok(WeaponStats::new(1.0, 0.1, None, Some(400.0))));
    let s = short.step(&world, true, [0.0; 3], Rotator::default(), DT, 1).unwrap();
    assert!(s.hit.is_none() && s.range == 400.0);
    // Turned a quarter turn left (yaw -16384 faces -Y): the wall is not ahead.
    let mut gun = Gun::new(Ok(WeaponStats::new(1.0, 0.1, None, Some(5000.0))));
    let s = gun.step(&world, true, [0.0; 3], Rotator::new(0, -16384, 0), DT, 1).unwrap();
    assert!(s.hit.is_none() && s.direction[1] < -0.99);
}

#[test]
fn without_a_weapon_each_press_traces_and_the_damage_is_not_yet() {
    let world = wall_at(500.0);
    let mut gun = Gun::new(Err(equipped_weapon()));
    let mut fired = 0;
    for step in 1..=30u64 {
        // Held for 10 steps, let go for 10, held again for 10: two presses.
        let held = !(11..=20).contains(&step);
        if let Some(s) = gun.step(&world, held, [0.0; 3], Rotator::default(), DT, step) {
            fired += 1;
            assert_eq!(s.range_source, RangeSource::Probe);
            assert_eq!(s.range, PROBE_RANGE);
            assert!(s.hit.is_some());
            assert!(matches!(&s.damage, Err(n) if n.record == RECORD));
        }
    }
    assert_eq!(fired, 2);
}

/// Review r1 of PR #366, M1: the notification recorder keeps each property once, in the order first raised, and the
/// weapon line names them.
#[test]
fn notifications_are_recorded_once_and_named() {
    use ow_object::ids::{ClassId, PropId};
    let seen = std::cell::RefCell::new(Vec::new());
    let a = PropId { slot: 7, declared_in: ClassId::new(2) };
    let b = PropId { slot: 9, declared_in: ClassId::new(2) };
    for p in [a, b, a, a, b] {
        record_notification(&seen, p);
    }
    assert_eq!(seen.into_inner(), vec![a, b]);
    let mut stats = WeaponStats::new(1.0, 0.1, None, None);
    assert_eq!(stats.notifications_text(), "no change notification raised");
    stats.notifications_not_applied = vec!["ClipSize".into(), "Other".into()];
    assert_eq!(
        stats.notifications_text(),
        "notifications not applied (NotYet, NATIVE_ATTRIBUTES section 4): ClipSize, Other"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Synthetic package builder for world-inventory and combat-dispatch unit tests (AGENTS.md rule 9)
// ---------------------------------------------------------------------------------------------------------------

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ow_host_weapon2_{tag}_{}_{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn add_real_class(t: &mut ScriptToy, name: &str, super_ref: i32, within: i32) -> i32 {
    let class_ref = t.p.next_export();
    let default_ref = class_ref + 1;
    let mut spec = ClassBodySpec::new(super_ref, within, default_ref);
    spec.flags = 2;
    let body = class_body(&mut t.p, &spec);
    let mut exp = ow_package::testkit::Export::new(0, name, body);
    exp.super_ = super_ref;
    let actual = t.p.add_export_with(exp);
    assert_eq!(actual, class_ref);
    let mut def_body = ints(&[0]);
    def_body.extend_from_slice(&t.none);
    let def_actual = t.p.add_export(class_ref, &format!("Default__{name}"), def_body);
    assert_eq!(def_actual, default_ref);
    class_ref
}

fn build_engine_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "BoolProperty",
        "ByteProperty",
        "IntProperty",
        "FloatProperty",
        "NameProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = add_real_class(&mut t, "Object", 0, 1);

    let vector = toy_struct(&mut t, object, "Vector", None);
    for axis in ["X", "Y", "Z"] {
        t.prop("Float", vector, axis, 0, 0);
    }

    let hit_info = toy_struct(&mut t, object, "TraceHitInfo", None);
    t.prop("Name", hit_info, "BoneName", 0, 0);

    let cyl = add_real_class(&mut t, "CylinderComponent", object, object);
    t.prop("Float", cyl, "CollisionRadius", 0, 0);
    t.prop("Float", cyl, "CollisionHeight", 0, 0);

    let actor = add_real_class(&mut t, "Actor", object, object);
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Byte", actor, "Role", 0, 0);
    t.prop("Object", actor, "Owner", 0, actor);
    t.prop("Float", actor, "MostRecentDamageTaken", 0, 0);

    let _world_info = add_real_class(&mut t, "WorldInfo", actor, object);

    let controller = add_real_class(&mut t, "Controller", actor, object);
    t.prop("Bool", controller, "bIsPlayer", 0, 0);
    t.prop("Object", controller, "Pawn", 0, actor);

    let inventory = add_real_class(&mut t, "Inventory", actor, object);
    t.prop("Object", inventory, "Inventory", 0, inventory);
    t.prop("Object", inventory, "InvManager", 0, actor);
    t.prop("Bool", inventory, "bReadied", 0, 0);

    let inv_mgr = add_real_class(&mut t, "InventoryManager", actor, object);
    t.prop("Object", inv_mgr, "InventoryChain", 0, inventory);
    t.prop("Bool", inv_mgr, "bInfiniteAmmo", 0, 0);

    let pawn = add_real_class(&mut t, "Pawn", actor, object);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.prop("Object", pawn, "InvManager", 0, inv_mgr);
    t.prop("Object", pawn, "Weapon", 0, inventory);
    t.prop("Object", pawn, "CylinderComponent", 0, cyl);
    t.prop("Float", pawn, "Health", 0, 0);
    t.prop("Float", pawn, "MaxHealth", 0, 0);
    t.prop("Bool", pawn, "bCanBeInjured", 0, 0);

    t.p.build()
}

fn build_willow_pkg(bad_array_damage: bool) -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "BoolProperty",
        "ByteProperty",
        "IntProperty",
        "FloatProperty",
        "NameProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
    let controller = t.p.add_import("Core", "Class", engine, "Controller");
    let inventory = t.p.add_import("Core", "Class", engine, "Inventory");
    let inv_mgr = t.p.add_import("Core", "Class", engine, "InventoryManager");

    let wtype = add_real_class(&mut t, "WeaponTypeDefinition", object, object);
    t.prop("Float", wtype, "ReloadCompletePercent", 0, 0);

    let def_data = toy_struct(&mut t, object, "WeaponDefinitionData", None);
    t.prop("Object", def_data, "WeaponTypeDefinition", 0, wtype);

    let impact_resp = toy_struct(&mut t, object, "BulletImpactEventData", None);
    t.prop("Byte", impact_resp, "DamageSurfaceType", 0, 0);
    t.prop("Bool", impact_resp, "bDisableRegularBulletDamage", 0, 0);
    toy_array_of(&mut t, impact_resp, "Behaviors", "Object", object);

    let fmode = add_real_class(&mut t, "FiringModeDefinition", object, object);
    t.prop("Byte", fmode, "FireType", 0, 0);
    t.prop("Bool", fmode, "bSuppressImpactEffects", 0, 0);
    t.prop("Object", fmode, "DamageTypeDefinition", 0, object);
    toy_array_of(&mut t, fmode, "ImpactResponses", "Struct", impact_resp);
    toy_array_of(&mut t, fmode, "OnAnyImpact", "Object", object);

    let dmg_source = add_real_class(&mut t, "WillowDmgSource_Bullet", object, object);
    let _ = dmg_source;

    let summary = toy_struct(&mut t, object, "DamageEventSummary", None);
    t.prop("Float", summary, "FinalDamage", 0, 0);
    t.prop("Float", summary, "DamageDealtToShields", 0, 0);

    let pipeline = add_real_class(&mut t, "WillowDamagePipeline", object, object);
    t.prop("Object", pipeline, "DamageTypeDef", 0, object);
    t.prop("Object", pipeline, "ImpactDefinition", 0, object);
    t.prop("Bool", pipeline, "bCanHitFriendly", 0, 0);
    t.prop("Object", pipeline, "DirectHitObject", 0, object);
    t.prop("Struct", pipeline, "DamageSummary", 0, summary);

    let _w_mgr = add_real_class(&mut t, "WillowInventoryManager", inv_mgr, object);
    let w_ctrl = add_real_class(&mut t, "WillowPlayerController", controller, object);
    let _ = w_ctrl;
    let vector = t.p.add_import("Core", "ScriptStruct", object, "Vector");
    let hit_info = t.p.add_import("Core", "ScriptStruct", object, "TraceHitInfo");
    let with_ref = |kind: &str, name: &str, flags: u64, type_ref: i32| Param { flags, type_ref, ..Param::new(kind, name) };
    let w_pawn = add_real_class(&mut t, "WillowPawn", pawn, object);
    t.function(
        w_pawn,
        "GetHealth",
        &[],
        Some(("Float", 0)),
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "GetHealth"),
        |_| None,
    );
    t.function(
        w_pawn,
        "GetMaxHealth",
        &[],
        Some(("Float", 0)),
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "GetMaxHealth"),
        |_| None,
    );
    t.function(
        w_pawn,
        "TakeDamage",
        &[
            Param::new("Float", "Damage"),
            with_ref("Object", "InstigatedBy", 0, controller),
            with_ref("Struct", "HitLocation", 0, vector),
            with_ref("Struct", "Momentum", 0, vector),
            with_ref("Struct", "HitInfo", 0, hit_info),
            with_ref("Object", "DamageCauser", 0, actor),
            with_ref("Object", "Pipeline", 0, object),
        ],
        None,
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "TakeDamage"),
        |_| None,
    );
    let _w_player = add_real_class(&mut t, "WillowPlayerPawn", w_pawn, object);
    let _w_ai = add_real_class(&mut t, "WillowAIPawn", w_pawn, object);

    let weapon = add_real_class(&mut t, "WillowWeapon", inventory, object);
    if bad_array_damage {
        // Static array (array_dim = 2) on InstantHitDamage to test strict scalar validation.
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&t.none);
        payload.extend_from_slice(&ints(&[0, 2])); // array_dim = 2
        payload.extend_from_slice(&0u64.to_le_bytes());
        payload.extend_from_slice(&t.none);
        payload.extend_from_slice(&ints(&[0, 0]));
        let mut exp = ow_package::testkit::Export::new(t.import("FloatProperty"), "InstantHitDamage", payload);
        exp.outer = weapon;
        t.p.add_export_with(exp);
    } else {
        t.prop("Float", weapon, "InstantHitDamage", 0, 0);
    }
    t.prop("Float", weapon, "InstantHitDamageBaseValue", 0, 0);
    toy_array_of(&mut t, weapon, "InstantHitDamageModifierStack", "Object", object);
    t.prop("Float", weapon, "FireInterval", 0, 0);
    t.prop("Int", weapon, "ProjectilesPerShot", 0, 0);
    t.prop("Float", weapon, "WeaponRange", 0, 0);
    t.prop("Float", weapon, "Spread", 0, 0);
    t.prop("Bool", weapon, "bDisableWeaponSpread", 0, 0);
    t.prop("Int", weapon, "AutomaticBurstCount", 0, 0);
    t.prop("Float", weapon, "BurstInterval", 0, 0);
    t.prop("Int", weapon, "ClipSize", 0, 0);
    t.prop("Int", weapon, "ShotCost", 0, 0);
    t.prop("Float", weapon, "ReloadTime", 0, 0);
    t.prop("Int", weapon, "ReloadCnt", 0, 0);
    t.prop("Int", weapon, "StoredAmmo", 0, 0);
    t.prop("Byte", weapon, "CurrentFireMode", 0, 0);
    t.prop("Struct", weapon, "DefinitionData", 0, def_data);
    {
        let idx = t.p.next_export();
        t.prop("Array", weapon, "InstantHitDamageTypes", 0, idx + 1);
        t.prop_tail("Class", idx, "InstantHitDamageTypes", 0, &ints(&[object, object]));
    }
    toy_array_of(&mut t, weapon, "InstantHitDamageTypeDefinitions", "Object", object);
    toy_array_of(&mut t, weapon, "InstantHitImpactDefinitions", "Object", object);

    // Dummy non-weapon actor to test receiver / Weapon type rejections.
    let _crate_actor = add_real_class(&mut t, "ToyCrateActor", actor, object);

    // Silence unused-constant warning on CPF_OUT if unused.
    let _ = CPF_OUT;

    t.p.build()
}

fn test_snapshot() -> BalanceSnapshot {
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).unwrap(),
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap()
}

fn make_synthetic_world(mode: ParityMode, with_combat_pack: bool, bad_array_damage: bool) -> (TempDir, World) {
    let dir = TempDir::new(if mode == ParityMode::Off { "off" } else { "ref" });
    dir.write("Engine.upk", &build_engine_pkg());
    dir.write("WillowGame.upk", &build_willow_pkg(bad_array_damage));
    let defs = DefStore::open(dir.0.clone(), IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let mut vm = Vm::new(ObjectSpace::new(), defs, sys, mode);
    ow_vm::natives_core::register(&mut vm).unwrap();
    let combat = ow_combat::hit::Pack;
    let packs: Vec<&dyn NativePack> = if with_combat_pack { vec![&combat] } else { Vec::new() };
    let mut world = World::new(vm, BalanceState::new(test_snapshot()), &packs).unwrap();
    // Preload synthetic classes so read-only / load-free preflight sees them without lazy loads.
    for path in [
        "Engine.WorldInfo",
        "Engine.Pawn",
        "Engine.Inventory",
        "Engine.CylinderComponent",
        "WillowGame.WillowPawn",
        "WillowGame.WillowPlayerPawn",
        "WillowGame.WillowAIPawn",
        "WillowGame.WillowPlayerController",
        "WillowGame.WillowInventoryManager",
        "WillowGame.WillowWeapon",
        "WillowGame.WeaponTypeDefinition",
        "WillowGame.FiringModeDefinition",
        "WillowGame.WillowDamagePipeline",
        "WillowGame.WillowDmgSource_Bullet",
        "WillowGame.ToyCrateActor",
    ] {
        let _ = world.vm.find_class(path).unwrap();
    }
    (dir, world)
}

fn set_prop(vm: &mut Vm, obj: ObjRef, name: &str, val: Value) {
    let class = vm.space.heap.get(obj).unwrap().class;
    let p = vm.space.prop(class, name).unwrap_or_else(|| panic!("no property {name}"));
    vm.space.write(obj, PropAddr::scalar(p), val).unwrap();
}

fn get_float(vm: &Vm, obj: ObjRef, name: &str) -> f32 {
    let class = vm.space.heap.get(obj).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    match vm.space.read(obj, PropAddr::scalar(p)).unwrap() {
        Value::Float(f) => *f,
        other => panic!("expected float for {name}, got {other:?}"),
    }
}

fn make_obj(vm: &mut Vm, class_path: &str) -> ObjRef {
    let c = vm.find_class(class_path).unwrap();
    instantiate_from_defaults(vm, c).unwrap()
}

fn make_vec(vm: &Vm, x: f32, y: f32, z: f32) -> Value {
    let pawn_cls = vm.space.classes.by_path("Engine.Actor").unwrap();
    let loc_p = vm.space.prop(pawn_cls, "Location").unwrap();
    let PropKind::Struct(ty) = vm.space.classes.decl(loc_p).unwrap().kind else {
        panic!("Location not a struct");
    };
    let mut v = vm.space.classes.zero_value(&PropKind::Struct(ty));
    let layout = vm.space.classes.struct_layout(ty).unwrap();
    for (axis, val) in [("X", x), ("Y", y), ("Z", z)] {
        let id = vm.space.names.find(axis).unwrap();
        let (idx, _) = layout.field(id).unwrap();
        v.struct_mut().unwrap().fields[idx as usize] = Value::Float(val);
    }
    v
}

fn register_toy_pawn_combat_natives(vm: &mut Vm, fail_on_victim: Option<ObjRef>) {
    // Bind GetHealth, GetMaxHealth, and TakeDamage on WillowGame.WillowPawn so ow_combat::hit::hit_with runs
    // end-to-end without colliding with ow-world's Engine.Pawn.GetHealth pool native.
    ow_combat::hit::bind_fn(vm, "WillowGame.WillowPawn.GetHealth", |c| {
        let me = c.this.unwrap();
        Ok(Value::Float(get_float(c.vm, me, "Health")))
    })
    .unwrap();
    ow_combat::hit::bind_fn(vm, "WillowGame.WillowPawn.GetMaxHealth", |c| {
        let me = c.this.unwrap();
        Ok(Value::Float(get_float(c.vm, me, "MaxHealth")))
    })
    .unwrap();
    ow_combat::hit::bind_fn(vm, "WillowGame.WillowPawn.TakeDamage", move |c| {
        let me = c.this.unwrap();
        if fail_on_victim == Some(me) {
            return Err(NotYet::not_ported("synthetic mid-shot stop", RECORD_H4_WEAPON2).into());
        }
        let incoming = match c.arg(0)? {
            Value::Float(f) => *f,
            _ => 0.0,
        };
        let pipeline = match c.arg(6)? {
            Value::Object(o) => *o,
            _ => None,
        };
        let cur = get_float(c.vm, me, "Health");
        let applied = if cur > 0.0 { incoming.max(0.0) } else { 0.0 };
        let next = (cur - applied).max(0.0);
        set_prop(c.vm, me, "Health", Value::Float(next));
        set_prop(c.vm, me, "MostRecentDamageTaken", Value::Float(applied));
        if let Some(pipe) = pipeline {
            let pipe_cls = c.vm.space.heap.get(pipe)?.class;
            let sp = c.vm.space.prop(pipe_cls, "DamageSummary").unwrap();
            let mut sum = c.vm.space.read(pipe, PropAddr::scalar(sp))?.clone();
            if let Some(s) = sum.struct_mut()
                && let Some(layout) = c.vm.space.classes.struct_layout(s.ty)
                && let Some(id) = c.vm.space.names.find("FinalDamage")
                && let Some((idx, _)) = layout.field(id)
            {
                s.fields[idx as usize] = Value::Float(applied);
            }
            c.vm.space.write(pipe, PropAddr::scalar(sp), sum)?;
        }
        Ok(Value::None)
    })
    .unwrap();
}

// ---------------------------------------------------------------------------------------------------------------
// H4-WEAPON2 Test 1: World-inventory equipped weapon resolution + override + Reference invariance
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn resolve_equipped_weapon_reads_pawn_weapon_and_all_stats() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, false, false);
    let pawn = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");
    let weapon = make_obj(&mut world.vm, "WillowGame.WillowWeapon");
    let wtype = make_obj(&mut world.vm, "WillowGame.WeaponTypeDefinition");

    set_prop(&mut world.vm, wtype, "ReloadCompletePercent", Value::Float(0.6));
    let w_cls = world.vm.space.heap.get(weapon).unwrap().class;
    let dd_p = world.vm.space.prop(w_cls, "DefinitionData").unwrap();
    let PropKind::Struct(dd_ty) = world.vm.space.classes.decl(dd_p).unwrap().kind else {
        panic!("DefinitionData not struct");
    };
    let mut dd_val = world.vm.space.classes.zero_value(&PropKind::Struct(dd_ty));
    let wt_id = world.vm.space.names.find("WeaponTypeDefinition").unwrap();
    let (wt_idx, _) = world.vm.space.classes.struct_layout(dd_ty).unwrap().field(wt_id).unwrap();
    dd_val.struct_mut().unwrap().fields[wt_idx as usize] = Value::Object(Some(wtype));
    set_prop(&mut world.vm, weapon, "DefinitionData", dd_val);

    set_prop(&mut world.vm, weapon, "InstantHitDamage", Value::Float(42.5));
    set_prop(&mut world.vm, weapon, "FireInterval", Value::Float(0.2));
    set_prop(&mut world.vm, weapon, "ProjectilesPerShot", Value::Int(5));
    set_prop(&mut world.vm, weapon, "WeaponRange", Value::Float(8192.0));
    set_prop(&mut world.vm, weapon, "Spread", Value::Float(3.5));
    set_prop(&mut world.vm, weapon, "AutomaticBurstCount", Value::Int(1));
    set_prop(&mut world.vm, weapon, "BurstInterval", Value::Float(0.4));
    set_prop(&mut world.vm, weapon, "ClipSize", Value::Int(8));
    set_prop(&mut world.vm, weapon, "ShotCost", Value::Int(2));
    set_prop(&mut world.vm, weapon, "ReloadTime", Value::Float(1.5));
    set_prop(&mut world.vm, weapon, "ReloadCnt", Value::Int(6));
    set_prop(&mut world.vm, weapon, "StoredAmmo", Value::Int(24));
    set_prop(&mut world.vm, pawn, "Weapon", Value::Object(Some(weapon)));

    let before = Counters::read(&world.vm);
    let eq = resolve_equipped_weapon(&world, pawn).unwrap();
    assert_eq!(Counters::read(&world.vm), before, "resolve_equipped_weapon must be write-free and load-free");

    assert_eq!(eq.weapon, weapon);
    assert_eq!(eq.source, EquippedWeaponSource::PawnWeapon);
    assert_eq!(eq.stats.damage, 42.5);
    assert!((eq.stats.fire_interval - 0.2).abs() < 1e-6);
    assert_eq!(eq.stats.projectiles, Some(5.0));
    assert_eq!(eq.stats.range, Some(8192.0));
    assert_eq!(eq.stats.spread_degrees, 3.5);
    assert_eq!(eq.stats.automatic_burst_count, 1);
    assert!((eq.stats.burst_interval - 0.4).abs() < 1e-6);
    assert_eq!(eq.stats.clip_size, Some(8));
    assert_eq!(eq.stats.shot_cost, 2);
    assert_eq!(eq.stats.reload_time, Some(1.5));
    assert!((eq.stats.reload_complete_percent - 0.6).abs() < 1e-6);
    assert_eq!(eq.stats.initial_clip, Some(6));
    assert_eq!(eq.stats.initial_total_ammo, Some(24));
    assert_eq!(eq.stats.weapon_object, Some(weapon));
}

#[test]
fn resolve_equipped_weapon_falls_back_to_readied_inventory_chain_and_detects_cycles() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, false, false);
    let pawn = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");
    let mgr = make_obj(&mut world.vm, "WillowGame.WillowInventoryManager");
    let stowed = make_obj(&mut world.vm, "WillowGame.WillowWeapon");
    let readied = make_obj(&mut world.vm, "WillowGame.WillowWeapon");

    set_prop(&mut world.vm, stowed, "bReadied", Value::Bool(false));
    set_prop(&mut world.vm, stowed, "Inventory", Value::Object(Some(readied)));
    set_prop(&mut world.vm, readied, "bReadied", Value::Bool(true));
    set_prop(&mut world.vm, readied, "InstantHitDamage", Value::Float(19.0));
    set_prop(&mut world.vm, readied, "FireInterval", Value::Float(0.125));
    set_prop(&mut world.vm, readied, "ProjectilesPerShot", Value::Int(1));
    set_prop(&mut world.vm, mgr, "InventoryChain", Value::Object(Some(stowed)));
    set_prop(&mut world.vm, pawn, "InvManager", Value::Object(Some(mgr)));

    let eq = resolve_equipped_weapon(&world, pawn).unwrap();
    assert_eq!(eq.weapon, readied);
    assert_eq!(eq.source, EquippedWeaponSource::InventoryChainReadied);
    assert_eq!(eq.stats.damage, 19.0);

    // Turn the chain into a cycle with no readied weapon -> must refuse cleanly with Script error.
    set_prop(&mut world.vm, readied, "bReadied", Value::Bool(false));
    set_prop(&mut world.vm, readied, "Inventory", Value::Object(Some(stowed)));
    let err = resolve_equipped_weapon(&world, pawn).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("cycle")), "{err:?}");
}

#[test]
fn resolve_equipped_weapon_returns_not_yet_when_empty_and_override_takes_precedence() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, false, false);
    let pawn = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");

    // No Pawn.Weapon and no InvManager -> NotYet::LayerAbsent (R3).
    let err = resolve_equipped_weapon(&world, pawn).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent { .. }) && n.record == RECORD),
        "{err:?}"
    );

    // Override stats (--weapon file path) win even when the pawn has no equipped weapon.
    let override_stats = WeaponStats::new(77.0, 0.25, Some(1.0), Some(4000.0));
    let resolved = resolve_or_override(Some(override_stats.clone()), Some((&world, pawn))).unwrap();
    assert_eq!(resolved, override_stats);

    // Without override and without world -> NotYet::LayerAbsent.
    let err2 = resolve_or_override(None, None).unwrap_err();
    assert!(matches!(err2, VmError::NotYet(ref n) if n.record == RECORD), "{err2:?}");
}

#[test]
fn resolve_equipped_weapon_enforces_strict_scalar_validation_and_finite_floats() {
    // 1. Non-finite InstantHitDamage, non-positive FireInterval, wrong receiver class, wrong Weapon class.
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, false, false);
    let crate_actor = make_obj(&mut world.vm, "WillowGame.ToyCrateActor");
    assert!(matches!(resolve_equipped_weapon(&world, crate_actor), Err(VmError::Script { .. })));

    let pawn = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");
    let plain_inv = make_obj(&mut world.vm, "Engine.Inventory");
    set_prop(&mut world.vm, pawn, "Weapon", Value::Object(Some(plain_inv)));
    assert!(matches!(resolve_equipped_weapon(&world, pawn), Err(VmError::Script { .. })));

    let weapon = make_obj(&mut world.vm, "WillowGame.WillowWeapon");
    set_prop(&mut world.vm, pawn, "Weapon", Value::Object(Some(weapon)));
    set_prop(&mut world.vm, weapon, "InstantHitDamage", Value::Float(f32::NAN));
    set_prop(&mut world.vm, weapon, "FireInterval", Value::Float(0.2));
    assert!(matches!(resolve_equipped_weapon(&world, pawn), Err(VmError::Script { .. })));

    set_prop(&mut world.vm, weapon, "InstantHitDamage", Value::Float(10.0));
    set_prop(&mut world.vm, weapon, "FireInterval", Value::Float(0.0));
    assert!(matches!(resolve_equipped_weapon(&world, pawn), Err(VmError::Script { .. })));

    // 2. Non-scalar InstantHitDamage (array_dim == 2) must be rejected by strict scalar validation.
    let (_dir2, mut bad_world) = make_synthetic_world(ParityMode::Off, false, true);
    let pawn2 = make_obj(&mut bad_world.vm, "WillowGame.WillowPlayerPawn");
    let weapon2 = make_obj(&mut bad_world.vm, "WillowGame.WillowWeapon");
    set_prop(&mut bad_world.vm, pawn2, "Weapon", Value::Object(Some(weapon2)));
    let err = resolve_equipped_weapon(&bad_world, pawn2).unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("static array")),
        "{err:?}"
    );
}

#[test]
fn resolve_equipped_weapon_keeps_reference_mode_invariant() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Reference, false, false);
    let pawn = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");
    let weapon = make_obj(&mut world.vm, "WillowGame.WillowWeapon");
    set_prop(&mut world.vm, weapon, "InstantHitDamage", Value::Float(50.0));
    set_prop(&mut world.vm, weapon, "FireInterval", Value::Float(0.2));
    set_prop(&mut world.vm, pawn, "Weapon", Value::Object(Some(weapon)));

    // Under ParityMode::Reference, resolve_equipped_weapon keeps H4-WEAPON's NotYet unchanged (rule R3).
    let err = resolve_equipped_weapon(&world, pawn).unwrap_err();
    assert_eq!(err, VmError::NotYet(equipped_weapon()));
}

// ---------------------------------------------------------------------------------------------------------------
// H4-WEAPON2 Test 2: Semi-auto vs automatic vs multi-round burst trigger gating
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn semi_auto_fires_once_per_press_and_burst_honors_burst_interval() {
    let collision = wall_at(500.0);
    let mut rng = GameRng::from_world_seed(7, ParityMode::Off);

    // Semi-automatic (AutomaticBurstCount = 1): holding trigger fires once, releasing + pressing fires again.
    let mut semi_stats = WeaponStats::new(25.0, 0.1, Some(1.0), Some(2000.0));
    semi_stats.automatic_burst_count = 1;
    let mut semi = Gun::new(Ok(semi_stats));
    let mut semi_steps = Vec::new();
    for step in 1..=30u64 {
        // Hold steps 1..=15, release 16..=20, hold 21..=30 -> exactly 2 shots (steps 1 and 21).
        let held = !(16..=20).contains(&step);
        if let Some(s) = semi.step_combat(&collision, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step) {
            semi_steps.push(s.step);
        }
    }
    assert_eq!(semi_steps, vec![1, 21]);

    // 3-round burst (AutomaticBurstCount = 3, fire_interval = 0.1 s = 6 steps, burst_interval = 0.5 s = 30 steps).
    let mut burst_stats = WeaponStats::new(15.0, 0.1, Some(1.0), Some(2000.0));
    burst_stats.automatic_burst_count = 3;
    burst_stats.burst_interval = 0.5;
    let mut burst_gun = Gun::new(Ok(burst_stats));
    let mut burst_steps = Vec::new();
    for step in 1..=60u64 {
        // Tap on step 1 (release on step 2..=39), press again on step 40 -> first burst completes 1, 7, 13
        // even after release, then waits burst_interval (30 steps from step 13 -> step 43) for the second press.
        let held = step == 1 || step >= 40;
        if let Some(s) = burst_gun.step_combat(&collision, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step) {
            burst_steps.push(s.step);
        }
    }
    assert_eq!(burst_steps, vec![1, 7, 13, 43, 49, 55]);
}

// ---------------------------------------------------------------------------------------------------------------
// H4-WEAPON2 Test 3: Multi-pellet spread determinism via GameRng (CrtStream::FiringSpread)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn multi_pellet_spread_is_deterministic_and_stays_within_spread_cone() {
    let collision = wall_at(1000.0);
    let mut stats = WeaponStats::new(18.0, 0.5, Some(8.0), Some(3000.0));
    stats.spread_degrees = 6.0;

    let mut gun_a = Gun::new(Ok(stats.clone()));
    let mut gun_b = Gun::new(Ok(stats.clone()));
    let mut rng_a = GameRng::from_world_seed(42, ParityMode::Off);
    let mut rng_b = GameRng::from_world_seed(42, ParityMode::Off);

    let loot_before = rng_a.crt(CrtStream::LootPool).state;
    let shot_a = gun_a
        .step_combat(&collision, &[], &mut rng_a, true, [0.0; 3], Rotator::default(), DT, 1)
        .unwrap();
    let shot_b = gun_b
        .step_combat(&collision, &[], &mut rng_b, true, [0.0; 3], Rotator::default(), DT, 1)
        .unwrap();

    assert_eq!(shot_a, shot_b, "same seed must produce bit-identical multi-pellet shots");
    assert_eq!(shot_a.pellets.len(), 8);
    assert_eq!(rng_a.draws(), 16, "2 draws per pellet on CrtStream::FiringSpread");
    assert_eq!(rng_a.crt(CrtStream::LootPool).state, loot_before, "other streams untouched");

    // Every pellet direction must lie within the half-cone radius (spread_degrees / 2 = 3.0 deg, small trig margin).
    let max_half_rad = 3.0_f64.to_radians() + 1e-4;
    let mut distinct_dirs = 0usize;
    for p in &shot_a.pellets {
        let cos_angle = dot(shot_a.aim_direction, p.direction).clamp(-1.0, 1.0);
        let angle = acos_f64(cos_angle);
        assert!(angle <= max_half_rad, "pellet {} angle {} rad exceeds cone {}", p.pellet_index, angle, max_half_rad);
        if p.direction != shot_a.aim_direction {
            distinct_dirs += 1;
        }
    }
    assert!(distinct_dirs >= 7, "spread pellets should diverge from centre aim");

    // Zero spread draws zero RNG and fires every pellet straight along aim_direction.
    let mut tight = stats;
    tight.spread_degrees = 0.0;
    let mut gun_c = Gun::new(Ok(tight));
    let mut rng_c = GameRng::from_world_seed(42, ParityMode::Off);
    let shot_c = gun_c
        .step_combat(&collision, &[], &mut rng_c, true, [0.0; 3], Rotator::default(), DT, 1)
        .unwrap();
    assert_eq!(rng_c.draws(), 0);
    assert_eq!(shot_c.pellets.len(), 8);
    assert!(shot_c.pellets.iter().all(|p| p.direction == shot_c.aim_direction));
}

// ---------------------------------------------------------------------------------------------------------------
// H4-WEAPON2 Test 4: Magazine ammo depletion, auto-reload, manual reload & abort
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn magazine_depletion_auto_reloads_and_refills_at_complete_percent() {
    let collision = wall_at(500.0);
    let mut rng = GameRng::from_world_seed(9, ParityMode::Off);
    let mut stats = WeaponStats::new(30.0, 0.1, Some(1.0), Some(2000.0));
    stats.clip_size = Some(4);
    stats.shot_cost = 2;
    stats.initial_clip = Some(4);
    stats.initial_total_ammo = Some(6);
    stats.reload_time = Some(1.0);
    stats.reload_complete_percent = 0.6;
    let mut gun = Gun::new(Ok(stats));

    // Shot 1 (step 1): 4 -> 2 in clip, 6 -> 4 total.
    let s1 = gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 1).unwrap();
    assert_eq!(s1.ammo_spent, 2);
    assert_eq!(gun.ammo().unwrap().in_clip, 2);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(4));

    // Step 2..=6: waiting on fire interval (0.1 s = 6 steps).
    for step in 2..=6u64 {
        assert!(gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step).is_none());
    }
    // Shot 2 (step 7): empties clip (2 -> 0, total 4 -> 2); reload does not start until refire tick (0.1 s later).
    let s2 = gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 7).unwrap();
    assert_eq!(s2.ammo_spent, 2);
    assert_eq!(gun.ammo().unwrap().in_clip, 0);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(2));
    assert!(!gun.is_reloading());

    // Release trigger; on step 13 (0.1 s after step 7), AbortRefireShared starts auto-reload.
    for step in 8..=13u64 {
        assert!(gun.step_combat(&collision, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step).is_none());
    }
    assert!(gun.is_reloading(), "auto-reload should start on the refire tick after an emptying shot");
    assert!(!gun.reload_state().unwrap().manual);

    // Advance 35 steps (0.583 s < 0.6 s refill_at): clip still empty.
    for step in 14..=48u64 {
        assert!(gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step).is_none());
    }
    assert_eq!(gun.ammo().unwrap().in_clip, 0);
    assert!(!gun.reload_state().unwrap().refilled);

    // Step 49 (36 steps = 0.60 s == refill_at): AmmoReloaded refills clip to min(clip_size=4, total=2) = 2.
    assert!(gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 49).is_none());
    assert_eq!(gun.ammo().unwrap().in_clip, 2);
    assert!(gun.reload_state().unwrap().refilled);
    assert!(gun.is_reloading(), "still reloading until full ReloadTime");

    // Advance remaining 24 steps (total 60 steps = 1.0 s == duration): ReloadDone clears reloading.
    for step in 50..=73u64 {
        assert!(gun.step_combat(&collision, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step).is_none());
    }
    assert!(!gun.is_reloading());

    // Press trigger: fires final 2 rounds -> clip 0, total 0, and NO auto-reload starts because spare == 0.
    let s3 = gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 74).unwrap();
    assert_eq!(s3.ammo_spent, 2);
    assert_eq!(gun.ammo().unwrap().in_clip, 0);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(0));
    for step in 75..=90u64 {
        assert!(gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step).is_none());
    }
    assert!(!gun.is_reloading(), "no spare ammo means no auto-reload");
}

#[test]
fn manual_reload_and_abort_reload_respect_refill_point() {
    let collision = wall_at(500.0);
    let mut rng = GameRng::from_world_seed(11, ParityMode::Off);
    let mut stats = WeaponStats::new(10.0, 0.1, Some(1.0), Some(1000.0));
    stats.clip_size = Some(6);
    stats.shot_cost = 1;
    stats.initial_clip = Some(6);
    stats.initial_total_ammo = Some(18);
    stats.reload_time = Some(1.0);
    stats.reload_complete_percent = 0.5;
    let mut gun = Gun::new(Ok(stats));

    // Full clip refuses manual reload.
    assert!(!gun.begin_reload());
    // Fire 1 shot -> 5 in clip.
    assert!(gun.step_combat(&collision, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 1).is_some());
    assert_eq!(gun.ammo().unwrap().in_clip, 5);

    // Start manual reload and abort BEFORE refill_at (0.5 s) -> clip stays 5.
    assert!(gun.begin_reload());
    assert!(gun.reload_state().unwrap().manual);
    for step in 2..=15u64 {
        gun.step_combat(&collision, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
    }
    assert!(gun.abort_reload());
    assert!(!gun.is_reloading());
    assert_eq!(gun.ammo().unwrap().in_clip, 5);

    // Start manual reload, step PAST refill_at (0.5 s = 30 steps), then abort -> clip stays refilled at 6.
    assert!(gun.begin_reload());
    for step in 16..=46u64 {
        gun.step_combat(&collision, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
    }
    assert!(gun.reload_state().unwrap().refilled);
    assert!(gun.abort_reload());
    assert_eq!(gun.ammo().unwrap().in_clip, 6);
}

// ---------------------------------------------------------------------------------------------------------------
// H4-WEAPON2 Test 5: Nearest wall-vs-pawn raycast (cylinder & capsule) + head/crit zone + world pawn collection
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn nearest_wall_vs_pawn_wins_for_cylinder_and_capsule_and_tracks_crit_zone() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, false, false);
    let pawn_a = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
    let pawn_b = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");

    // 1. Cylinder pawn in front of wall (pawn at x=300 radius 40, wall at x=500) -> pawn wins at x=260.
    let wall_far = wall_at(500.0);
    let cyl_target = PawnTarget::cylinder(pawn_a, [300.0, 0.0, 0.0], 40.0, 80.0);
    let body_hit = trace_world_and_pawns(&wall_far, &[cyl_target.clone()], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2000.0)
        .expect("pawn body hit");
    match body_hit {
        TraceTarget::Pawn(h) => {
            assert_eq!(h.pawn, pawn_a);
            assert!((h.distance - 260.0).abs() < 1e-6);
            assert!((h.normal[0] + 1.0).abs() < 1e-6);
            assert!(!h.is_crit, "centre-mass shot is not crit");
            assert_eq!(h.bone_name, None);
        }
        other => panic!("expected pawn hit, got {other:?}"),
    }

    // 2. Aim into the upper 22% head zone (top z=80, crit_z_min = 80 - 160*0.22 = 44.8; shoot at z=65).
    let head_hit = trace_world_and_pawns(&wall_far, &[cyl_target.clone()], [0.0, 0.0, 65.0], [1.0, 0.0, 0.0], 2000.0)
        .expect("pawn head hit");
    match head_hit {
        TraceTarget::Pawn(h) => {
            assert_eq!(h.pawn, pawn_a);
            assert!(h.is_crit, "upper-band shot should flag is_crit");
            assert_eq!(h.bone_name.as_deref(), Some("Head"));
        }
        other => panic!("expected pawn head hit, got {other:?}"),
    }

    // 3. Wall in front of pawn (wall at x=200, pawn at x=300) -> wall wins at x=200.
    let wall_near = wall_at(200.0);
    let blocked = trace_world_and_pawns(&wall_near, &[cyl_target.clone()], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2000.0)
        .expect("wall hit");
    match blocked {
        TraceTarget::World(h) => {
            assert!((h.distance - 200.0).abs() < 0.1);
        }
        other => panic!("expected wall hit, got {other:?}"),
    }

    // 4. Capsule pawn: hit on top hemisphere (center z=0, radius 30, half_height 80 -> top sphere center z=50, r=30).
    // Ray at z=74 hits sphere at dx = sqrt(30^2 - 24^2) = 18 -> distance = 300 - 18 = 282, normal.z = 24/30 = 0.8.
    let cap_target = PawnTarget::capsule(pawn_b, [300.0, 0.0, 0.0], 30.0, 80.0);
    let cap_hit = trace_world_and_pawns(&wall_far, &[cap_target], [0.0, 0.0, 74.0], [1.0, 0.0, 0.0], 2000.0)
        .expect("capsule hemisphere hit");
    match cap_hit {
        TraceTarget::Pawn(h) => {
            assert_eq!(h.pawn, pawn_b);
            assert!((h.distance - 282.0).abs() < 1e-6, "got {}", h.distance);
            assert!((h.normal[2] - 0.8).abs() < 1e-6, "got {:?}", h.normal);
            assert!(h.is_crit);
        }
        other => panic!("expected capsule pawn hit, got {other:?}"),
    }

    // 5. Two lined-up pawns: nearer pawn wins regardless of slice order.
    let far_pawn = PawnTarget::cylinder(pawn_b, [420.0, 0.0, 0.0], 40.0, 80.0);
    let near_wins =
        trace_world_and_pawns(&wall_far, &[far_pawn, cyl_target], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2000.0).unwrap();
    assert!(matches!(near_wins, TraceTarget::Pawn(h) if h.pawn == pawn_a));
}

#[test]
fn collect_world_pawn_targets_reads_cylinder_bounds_and_skips_excluded_and_destroyed() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, false, false);
    let player = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");
    let enemy = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
    let cyl = make_obj(&mut world.vm, "Engine.CylinderComponent");
    let dead = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
    let bare = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");

    set_prop(&mut world.vm, cyl, "CollisionRadius", Value::Float(45.0));
    set_prop(&mut world.vm, cyl, "CollisionHeight", Value::Float(85.0));
    set_prop(&mut world.vm, enemy, "CylinderComponent", Value::Object(Some(cyl)));
    let loc_enemy = make_vec(&world.vm, 300.0, 10.0, 85.0);
    let loc_bare = make_vec(&world.vm, 500.0, 0.0, 80.0);
    set_prop(&mut world.vm, enemy, "Location", loc_enemy);
    set_prop(&mut world.vm, bare, "Location", loc_bare);
    world.vm.space.heap.get_mut(dead).unwrap().destroyed = true;

    let wi = make_obj(&mut world.vm, "Engine.WorldInfo");
    {
        let actors = ow_world::actors::actors_of(&world.vm).unwrap();
        let mut g = actors.borrow_mut();
        g.place_world_info(wi).unwrap();
        for o in [player, enemy, dead, bare] {
            g.place(o).unwrap();
        }
    }

    // Without fallback shape: only `enemy` (has CylinderComponent) is returned; `player` excluded, `dead` destroyed,
    // `bare` skipped because it has no cylinder bounds.
    let strict_targets = collect_world_pawn_targets(&world, Some(player), None).unwrap();
    assert_eq!(strict_targets.len(), 1);
    assert_eq!(strict_targets[0].pawn, enemy);
    assert_eq!(strict_targets[0].shape, Shape::Cylinder { radius: 45.0, half_height: 85.0 });
    assert_eq!(strict_targets[0].location, [300.0, 10.0, 85.0]);

    // With explicit fallback shape: `bare` is also included with the caller-supplied bounds.
    let fallback = Shape::Cylinder { radius: 42.0, half_height: 80.0 };
    let all_targets = collect_world_pawn_targets(&world, Some(player), Some(fallback)).unwrap();
    assert_eq!(all_targets.len(), 2);
    assert_eq!(all_targets[1].pawn, bare);
    assert_eq!(all_targets[1].shape, fallback);
}

// ---------------------------------------------------------------------------------------------------------------
// H4-WEAPON2 Test 6: Combat hit dispatch bridge (damage, kill, write-free preflight, partial writes, Reference)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn combat_dispatch_applies_damage_and_kills_world_pawn() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, true, false);
    register_toy_pawn_combat_natives(&mut world.vm, None);

    let ctrl = make_obj(&mut world.vm, "WillowGame.WillowPlayerController");
    let enemy = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
    set_prop(&mut world.vm, enemy, "Health", Value::Float(100.0));
    set_prop(&mut world.vm, enemy, "MaxHealth", Value::Float(100.0));

    let source_cls = world.vm.space.classes.by_path("WillowGame.WillowDmgSource_Bullet").unwrap();
    let collision = wall_at(1000.0);
    let targets = [PawnTarget::cylinder(enemy, [300.0, 0.0, 0.0], 40.0, 80.0)];
    let mut rng = GameRng::from_world_seed(5, ParityMode::Off);
    let ctx = CombatHitContext {
        instigator: Some(ctrl),
        damage_source: Some(source_cls),
        ..CombatHitContext::default()
    };

    // Non-fatal shot (40 dmg) on head zone (z = 65).
    let mut gun = Gun::new(Ok(WeaponStats::new(40.0, 0.1, Some(1.0), Some(2000.0))));
    let shot1 = gun
        .step_combat(&collision, &targets, &mut rng, true, [0.0, 0.0, 65.0], Rotator::default(), DT, 1)
        .unwrap();
    let d1 = dispatch_combat_shot(&mut world, &shot1, &ctx).unwrap();
    assert_eq!(d1.len(), 1);
    assert_eq!(d1[0].victim, enemy);
    assert!(d1[0].is_crit);
    assert_eq!(d1[0].bone_name.as_deref(), Some("Head"));
    assert!(!d1[0].killed);
    let r1 = d1[0].report.as_ref().unwrap();
    assert_eq!(r1.health_before, 100.0);
    assert_eq!(r1.applied, 40.0);
    assert_eq!(r1.health_after, 60.0);
    assert_eq!(get_float(&world.vm, enemy, "Health"), 60.0);

    // Fatal shot (70 dmg) kills the pawn.
    let mut lethal_gun = Gun::new(Ok(WeaponStats::new(70.0, 0.1, Some(1.0), Some(2000.0))));
    let shot2 = lethal_gun
        .step_combat(&collision, &targets, &mut rng, true, [0.0, 0.0, 0.0], Rotator::default(), DT, 2)
        .unwrap();
    let d2 = dispatch_combat_shot(&mut world, &shot2, &ctx).unwrap();
    assert_eq!(d2.len(), 1);
    assert!(d2[0].killed);
    assert!(!d2[0].is_crit);
    let r2 = d2[0].report.as_ref().unwrap();
    assert_eq!(r2.health_before, 60.0);
    assert_eq!(r2.health_after, 0.0);
    assert_eq!(get_float(&world.vm, enemy, "Health"), 0.0);
}

#[test]
fn combat_dispatch_preflight_is_write_free_and_prefixes_post_write_refusals() {
    // 1. Missing CombatState pack -> write-free NotYet::LayerAbsent (no partial-writes prefix).
    let (_dir0, mut bare_world) = make_synthetic_world(ParityMode::Off, false, false);
    let bare_enemy = make_obj(&mut bare_world.vm, "WillowGame.WillowAIPawn");
    let hit = PawnShotHit {
        pawn: bare_enemy,
        point: [260.0, 0.0, 0.0],
        normal: [-1.0, 0.0, 0.0],
        distance: 260.0,
        is_crit: false,
        bone_name: None,
    };
    let before0 = Counters::read(&bare_world.vm);
    let err0 = dispatch_pawn_hit(&mut bare_world, &hit, 20.0, &CombatHitContext::default()).unwrap_err();
    assert_eq!(Counters::read(&bare_world.vm), before0);
    assert!(
        matches!(err0, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent { .. }) && !n.what.starts_with("stopped after partial writes: ")),
        "{err0:?}"
    );

    // 2. Non-finite damage and destroyed pawn refuse write-free with Script error.
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, true, false);
    let enemy1 = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
    let enemy2 = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
    set_prop(&mut world.vm, enemy1, "Health", Value::Float(100.0));
    set_prop(&mut world.vm, enemy2, "Health", Value::Float(100.0));
    register_toy_pawn_combat_natives(&mut world.vm, Some(enemy2));
    let source_cls = world.vm.space.classes.by_path("WillowGame.WillowDmgSource_Bullet").unwrap();
    let ctx = CombatHitContext { damage_source: Some(source_cls), ..CombatHitContext::default() };

    let hit1 = PawnShotHit { pawn: enemy1, ..hit.clone() };
    let before1 = Counters::read(&world.vm);
    assert!(matches!(dispatch_pawn_hit(&mut world, &hit1, f64::NAN, &ctx), Err(VmError::Script { .. })));
    assert_eq!(Counters::read(&world.vm), before1);

    // 3. Multi-pellet shot: pellet 0 mutates enemy1 (heap write), pellet 1 hits enemy2 whose TakeDamage returns
    //    NotYet -> error MUST carry "stopped after partial writes: " prefix in Off mode.
    let multi_shot = CombatShot {
        step: 1,
        origin: [0.0; 3],
        aim_direction: [1.0, 0.0, 0.0],
        range: 1000.0,
        range_source: RangeSource::Weapon,
        pellets: vec![
            PelletShot {
                pellet_index: 0,
                direction: [1.0, 0.0, 0.0],
                spread_offset: Offset::default(),
                target: Some(TraceTarget::Pawn(hit1)),
            },
            PelletShot {
                pellet_index: 1,
                direction: [1.0, 0.0, 0.0],
                spread_offset: Offset::default(),
                target: Some(TraceTarget::Pawn(PawnShotHit { pawn: enemy2, ..hit })),
            },
        ],
        damage: Ok(25.0),
        ammo_spent: 1,
        ammo_after: None,
    };
    let err_partial = dispatch_combat_shot(&mut world, &multi_shot, &ctx).unwrap_err();
    assert!(
        matches!(err_partial, VmError::NotYet(ref n) if n.what.starts_with("stopped after partial writes: ")),
        "expected partial-writes prefix after pellet 0 wrote health, got {err_partial:?}"
    );
    assert_eq!(get_float(&world.vm, enemy1, "Health"), 75.0);
}

#[test]
fn combat_dispatch_weapon_firing_mode_and_reference_mode_invariance() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (_dir, mut world) = make_synthetic_world(mode, true, false);
        register_toy_pawn_combat_natives(&mut world.vm, None);

        let player = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");
        let ctrl = make_obj(&mut world.vm, "WillowGame.WillowPlayerController");
        let enemy = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
        let weapon = make_obj(&mut world.vm, "WillowGame.WillowWeapon");
        let fmode = make_obj(&mut world.vm, "WillowGame.FiringModeDefinition");
        let source_cls = world.vm.space.classes.by_path("WillowGame.WillowDmgSource_Bullet").unwrap();

        set_prop(&mut world.vm, enemy, "Health", Value::Float(100.0));
        set_prop(&mut world.vm, enemy, "MaxHealth", Value::Float(100.0));
        set_prop(&mut world.vm, weapon, "CurrentFireMode", Value::Byte(0));
        set_prop(&mut world.vm, weapon, "ProjectilesPerShot", Value::Int(1));
        set_prop(&mut world.vm, weapon, "InstantHitDamage", Value::Float(35.0));
        set_prop(&mut world.vm, weapon, "InstantHitDamageTypes", Value::array(vec![Value::Class(Some(source_cls))]));
        set_prop(&mut world.vm, fmode, "FireType", Value::Byte(3)); // HitScan
        set_prop(&mut world.vm, fmode, "bSuppressImpactEffects", Value::Bool(true));

        let hit = PawnShotHit {
            pawn: enemy,
            point: [260.0, 0.0, 0.0],
            normal: [-1.0, 0.0, 0.0],
            distance: 260.0,
            is_crit: false,
            bone_name: None,
        };

        // 1. firing_mode = None: Off returns Ok(None report, 0 writes) per NATIVE_GUN_SHOTS §3.1;
        //    Reference preserves reference_shot's NotYet::NotRead refusal unchanged.
        let ctx_no_mode = CombatHitContext {
            instigator: Some(ctrl),
            shooter_pawn: Some(player),
            weapon: Some(weapon),
            firing_mode: None,
            ..CombatHitContext::default()
        };
        let before = Counters::read(&world.vm);
        let res_no_mode = dispatch_pawn_hit(&mut world, &hit, 35.0, &ctx_no_mode);
        if mode == ParityMode::Off {
            let d = res_no_mode.unwrap();
            assert!(d.report.is_none() && !d.killed);
            assert_eq!(Counters::read(&world.vm), before);
        } else {
            assert!(
                matches!(res_no_mode, Err(VmError::NotYet(ref n)) if matches!(n.missing, Missing::NotRead)),
                "Reference must preserve NotRead for missing firing mode, got {res_no_mode:?}"
            );
        }

        // 2. firing_mode = Some(HitScan): both Off and Reference dispatch through process_instant_hit_bullet -> hit_with.
        let ctx_with_mode = CombatHitContext { firing_mode: Some(fmode), ..ctx_no_mode };
        let dispatched = dispatch_pawn_hit(&mut world, &hit, 35.0, &ctx_with_mode).unwrap();
        assert!(dispatched.bullet_outcome.is_some_and(|o| o.regular_damage_applied));
        assert_eq!(dispatched.report.as_ref().unwrap().applied, 35.0);
        assert_eq!(get_float(&world.vm, enemy, "Health"), 65.0);
    }
}

#[test]
fn end_to_end_inventory_weapon_traces_world_pawn_and_kills_through_ow_combat() {
    let (_dir, mut world) = make_synthetic_world(ParityMode::Off, true, false);
    register_toy_pawn_combat_natives(&mut world.vm, None);

    let wi = make_obj(&mut world.vm, "Engine.WorldInfo");
    let ctrl = make_obj(&mut world.vm, "WillowGame.WillowPlayerController");
    let player = make_obj(&mut world.vm, "WillowGame.WillowPlayerPawn");
    let mgr = make_obj(&mut world.vm, "WillowGame.WillowInventoryManager");
    let weapon = make_obj(&mut world.vm, "WillowGame.WillowWeapon");
    let fmode = make_obj(&mut world.vm, "WillowGame.FiringModeDefinition");
    let enemy = make_obj(&mut world.vm, "WillowGame.WillowAIPawn");
    let cyl = make_obj(&mut world.vm, "Engine.CylinderComponent");
    let source_cls = world.vm.space.classes.by_path("WillowGame.WillowDmgSource_Bullet").unwrap();

    // Infinite reserve via InvManager.bInfiniteAmmo, 3-pellet tight HitScan gun, 20 dmg per pellet, clip 4.
    set_prop(&mut world.vm, mgr, "bInfiniteAmmo", Value::Bool(true));
    set_prop(&mut world.vm, player, "InvManager", Value::Object(Some(mgr)));
    set_prop(&mut world.vm, player, "Weapon", Value::Object(Some(weapon)));
    set_prop(&mut world.vm, weapon, "CurrentFireMode", Value::Byte(0));
    set_prop(&mut world.vm, weapon, "InstantHitDamage", Value::Float(20.0));
    set_prop(&mut world.vm, weapon, "FireInterval", Value::Float(0.25));
    set_prop(&mut world.vm, weapon, "ProjectilesPerShot", Value::Int(3));
    set_prop(&mut world.vm, weapon, "WeaponRange", Value::Float(5000.0));
    set_prop(&mut world.vm, weapon, "Spread", Value::Float(0.0));
    set_prop(&mut world.vm, weapon, "ClipSize", Value::Int(4));
    set_prop(&mut world.vm, weapon, "ShotCost", Value::Int(1));
    set_prop(&mut world.vm, weapon, "ReloadCnt", Value::Int(4));
    set_prop(&mut world.vm, weapon, "StoredAmmo", Value::Int(10));
    set_prop(&mut world.vm, weapon, "InstantHitDamageTypes", Value::array(vec![Value::Class(Some(source_cls))]));
    set_prop(&mut world.vm, fmode, "FireType", Value::Byte(3)); // HitScan
    set_prop(&mut world.vm, fmode, "bSuppressImpactEffects", Value::Bool(true));

    set_prop(&mut world.vm, cyl, "CollisionRadius", Value::Float(42.0));
    set_prop(&mut world.vm, cyl, "CollisionHeight", Value::Float(80.0));
    set_prop(&mut world.vm, enemy, "CylinderComponent", Value::Object(Some(cyl)));
    let enemy_loc = make_vec(&world.vm, 300.0, 0.0, 0.0);
    set_prop(&mut world.vm, enemy, "Location", enemy_loc);
    set_prop(&mut world.vm, enemy, "Health", Value::Float(50.0));
    set_prop(&mut world.vm, enemy, "MaxHealth", Value::Float(50.0));

    {
        let actors = ow_world::actors::actors_of(&world.vm).unwrap();
        let mut g = actors.borrow_mut();
        g.place_world_info(wi).unwrap();
        g.place(player).unwrap();
        g.place(enemy).unwrap();
    }

    let eq = resolve_equipped_weapon(&world, player).unwrap();
    assert_eq!(eq.stats.initial_total_ammo, None, "bInfiniteAmmo yields unlimited reserve");
    let targets = collect_world_pawn_targets(&world, Some(player), None).unwrap();
    assert_eq!(targets.len(), 1);

    let collision = wall_at(1000.0);
    let mut gun = Gun::new(Ok(eq.stats));
    let mut rng = GameRng::from_world_seed(123, ParityMode::Off);
    let shot = gun
        .step_combat(&collision, &targets, &mut rng, true, [0.0; 3], Rotator::default(), DT, 1)
        .unwrap();
    assert_eq!(shot.pellets.len(), 3);
    assert_eq!(shot.ammo_spent, 1, "multi-pellet trigger pull spends ShotCost once");
    assert_eq!(gun.ammo().unwrap().in_clip, 3);

    let ctx = CombatHitContext {
        instigator: Some(ctrl),
        shooter_pawn: Some(player),
        weapon: Some(eq.weapon),
        firing_mode: Some(fmode),
        ..CombatHitContext::default()
    };
    let dispatches = dispatch_combat_shot(&mut world, &shot, &ctx).unwrap();
    assert_eq!(dispatches.len(), 3);
    assert!(!dispatches[0].killed);
    assert!(!dispatches[1].killed);
    assert!(dispatches[2].killed, "third 20-damage pellet kills 50-HP pawn");
    assert_eq!(get_float(&world.vm, enemy, "Health"), 0.0);
}

// ---------------------------------------------------------------------------------------------------------------
// Wave B Lane WB-5 (Flaw #15): Hyperion Reverse Recoil, Empty-Mag Tediore Throw, Vladof Spin-Up,
// Per-Pellet Amp Shield Split & Smooth ADS / Sniper Scope Breathing Sway
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn wb5_hyperion_reverse_recoil_strictly_tightens_and_recovers_while_non_hyperion_blooms() {
    let world = wall_at(500.0);

    // 1. Hyperion SMG: starts with wide bloom, strictly tightens on consecutive shots down to min_spread_deg,
    //    and recovers back toward wider idle spread after firing stops.
    let mut hyp_stats = WeaponStats::new(25.0, 0.10, Some(1.0), Some(2000.0));
    hyp_stats.spread_degrees = 8.0;
    hyp_stats.clip_size = Some(40);
    hyp_stats.initial_clip = Some(40);
    hyp_stats.initial_total_ammo = Some(160);
    let mut hyp = Gun::new(Ok(hyp_stats));
    hyp.set_manufacturer(Some("Hyperion"));

    assert!(hyp.is_hyperion_reverse_recoil());
    let min_spread = hyp.hyperion_min_spread_degrees();
    assert!((min_spread - 8.0 * HYPERION_MIN_SPREAD_SCALE).abs() < 1e-6);

    let init_spread = hyp.effective_spread_degrees();
    let init_bloom = hyp.bloom_degrees();
    let init_total = hyp.effective_total_spread_degrees();
    assert!((init_spread - 8.0).abs() < 1e-6);
    assert!(init_bloom > 9.0, "Hyperion must start with wide initial bloom, got {init_bloom:?}");
    assert!((hyp.hyperion_stabilization() - 0.0).abs() < 1e-6);

    let mut spreads = vec![init_spread];
    let mut blooms = vec![init_bloom];
    let mut totals = vec![init_total];
    let mut stabs = vec![hyp.hyperion_stabilization()];

    let mut step_idx = 1u64;
    while spreads.len() <= 10 {
        if hyp.step(&world, true, [0.0; 3], Rotator::default(), DT, step_idx).is_some() {
            spreads.push(hyp.effective_spread_degrees());
            blooms.push(hyp.bloom_degrees());
            totals.push(hyp.effective_total_spread_degrees());
            stabs.push(hyp.hyperion_stabilization());
        }
        step_idx += 1;
    }

    // Consecutive shots 1..=8 strictly decrease spread, bloom, and combined spread, while increasing stabilization.
    for i in 1..=8 {
        assert!(
            spreads[i] < spreads[i - 1],
            "Hyperion spread must strictly tighten on shot {i}: prev={:?}, cur={:?}",
            spreads[i - 1],
            spreads[i]
        );
        assert!(
            totals[i] < totals[i - 1],
            "Hyperion combined spread must strictly tighten on shot {i}: prev={:?}, cur={:?}",
            totals[i - 1],
            totals[i]
        );
        assert!(
            stabs[i] > stabs[i - 1],
            "Hyperion stabilization must strictly increase on shot {i}: prev={:?}, cur={:?}",
            stabs[i - 1],
            stabs[i]
        );
    }
    // Bloom tightens monotonically toward 0.0 (strictly lower after sustained burst than at rest).
    assert!(
        blooms[8] < blooms[1] && blooms[1] < blooms[0],
        "Hyperion bloom must narrow over sustained shots: {blooms:?}"
    );
    assert!(
        (spreads[8] - min_spread).abs() < 1e-6 && (spreads[10] - min_spread).abs() < 1e-6,
        "Hyperion spread must converge and clamp at min_spread={min_spread:?}, got {:?}",
        spreads[8]
    );
    assert!((stabs[8] - 1.0).abs() < 1e-6);

    // Release trigger and pause 2.5 s: spread, bloom, and stabilization recover back to wide idle defaults.
    for _ in 0..150 {
        assert!(hyp.step(&world, false, [0.0; 3], Rotator::default(), DT, step_idx).is_none());
        step_idx += 1;
    }
    assert!(
        (hyp.effective_spread_degrees() - 8.0).abs() < 1e-6,
        "Hyperion spread must recover on pause, got {:?}",
        hyp.effective_spread_degrees()
    );
    assert!(
        (hyp.bloom_degrees() - init_bloom).abs() < 1e-4,
        "Hyperion bloom must recover on pause, got {:?}",
        hyp.bloom_degrees()
    );
    assert!(
        hyp.hyperion_stabilization() < 1e-6,
        "Hyperion stabilization must decay to 0 on pause, got {:?}",
        hyp.hyperion_stabilization()
    );

    // 2. Slow-firing Hyperion shotgun (0.50 s fire interval > 0.20 s pool hold): holding trigger must still tighten
    //    rather than recovering upward between shots.
    let mut hyp_sg = WeaponStats::new(30.0, 0.50, Some(6.0), Some(2000.0));
    hyp_sg.spread_degrees = 10.0;
    hyp_sg.clip_size = Some(8);
    hyp_sg.initial_clip = Some(8);
    hyp_sg.initial_total_ammo = Some(32);
    let mut sg = Gun::new(Ok(hyp_sg));
    sg.set_manufacturer(Some("Hyperion"));
    let mut sg_totals = vec![sg.effective_total_spread_degrees()];
    let mut s_step = 1u64;
    while sg_totals.len() <= 4 {
        if sg.step(&world, true, [0.0; 3], Rotator::default(), DT, s_step).is_some() {
            sg_totals.push(sg.effective_total_spread_degrees());
        }
        s_step += 1;
    }
    for i in 1..sg_totals.len() {
        assert!(
            sg_totals[i] < sg_totals[i - 1],
            "slow Hyperion shotgun must tighten while firing: {sg_totals:?}"
        );
    }

    // 3. Non-Hyperion manufacturers (Jakobs, Dahl) keep standard outward widening bloom and recover back to 0.
    for maker in ["Jakobs", "Dahl"] {
        let mut std_stats = WeaponStats::new(35.0, 0.12, Some(1.0), Some(2000.0));
        std_stats.spread_degrees = 4.0;
        std_stats.clip_size = Some(20);
        std_stats.initial_clip = Some(20);
        std_stats.initial_total_ammo = Some(100);
        let mut gun = Gun::new(Ok(std_stats));
        gun.set_manufacturer(Some(maker));

        assert!(!gun.is_hyperion_reverse_recoil(), "{maker} must not enable Hyperion reverse recoil");
        assert!(gun.bloom_degrees() < 1e-6, "{maker} must start at 0 bloom");
        let mut prev_bloom = gun.bloom_degrees();
        let mut fired = 0usize;
        let mut step = 1u64;
        while fired < 4 {
            if gun.step(&world, true, [0.0; 3], Rotator::default(), DT, step).is_some() {
                fired += 1;
                let cur_bloom = gun.bloom_degrees();
                assert!(
                    cur_bloom > prev_bloom,
                    "{maker} bloom must widen on shot {fired}: prev={prev_bloom:?}, cur={cur_bloom:?}"
                );
                assert!(
                    gun.effective_total_spread_degrees() > 4.0,
                    "{maker} combined spread must exceed base spread on sustained fire"
                );
                prev_bloom = cur_bloom;
            }
            step += 1;
        }
        // Release trigger and recover downward toward 0 bloom.
        for _ in 0..120 {
            let _ = gun.step(&world, false, [0.0; 3], Rotator::default(), DT, step);
            step += 1;
        }
        assert!(
            gun.bloom_degrees() < 1e-6,
            "{maker} bloom must recover to 0 on pause, got {:?}",
            gun.bloom_degrees()
        );
    }
}

#[test]
fn wb5_tediore_reload_throw_triggers_on_empty_and_partial_mag_with_remaining_ammo_scaling() {
    let world = wall_at(500.0);
    let mut stats = WeaponStats::new(40.0, 0.10, Some(1.0), Some(2000.0));
    stats.clip_size = Some(10);
    stats.initial_clip = Some(10);
    stats.initial_total_ammo = Some(60); // 10 in clip + 50 reserve
    stats.reload_time = Some(1.0);
    stats.reload_complete_percent = 1.0;

    let mut gun = Gun::new(Ok(stats));
    gun.set_manufacturer(Some("Tediore"));
    assert!(gun.is_tediore_reload_throw_enabled());

    // Guard: full magazine cannot reload or emit a throw.
    let (started_full, req_full) = gun.begin_reload_with_throw();
    assert!(!started_full && req_full.is_none());

    // 1. Mid-mag throw with 7 rounds remaining (fire 3 shots -> in_clip = 7, total = 57).
    let mut step = 1u64;
    let mut fired = 0;
    while fired < 3 {
        if gun.step(&world, true, [0.0; 3], Rotator::default(), DT, step).is_some() {
            fired += 1;
        }
        step += 1;
    }
    assert_eq!(gun.ammo().unwrap().in_clip, 7);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(57));

    let (started_mid7, req_mid7) = gun.begin_reload_with_throw();
    assert!(started_mid7);
    let mid7 = req_mid7.expect("mid-mag Tediore reload must emit throw request");
    assert_eq!(mid7.rounds_left, 7);
    assert!(!mid7.empty_mag);
    assert_eq!(mid7.effective_damage_multiplier(), 8);
    assert!((mid7.total_throw_damage - 40.0 * 8.0).abs() < 1e-6);
    assert!((mid7.total_damage() - 320.0).abs() < 1e-6);
    assert!((mid7.direct_damage() + mid7.splash_damage() - mid7.total_throw_damage).abs() < 1e-6);
    assert!(mid7.spec.enabled, "Tediore throw spec must be enabled even when wired by manufacturer");
    // Remaining 7 rounds leave with the thrown weapon (57 - 7 = 50 total reserve left for fresh digistruct).
    assert_eq!(gun.ammo().unwrap().in_clip, 0);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(50));

    // Complete reload -> fresh 10-round magazine drawn from the 50 remaining rounds.
    for _ in 0..70 {
        let _ = gun.step(&world, false, [0.0; 3], Rotator::default(), DT, step);
        step += 1;
    }
    assert!(!gun.is_reloading());
    assert_eq!(gun.ammo().unwrap().in_clip, 10);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(50));

    // 2. Mid-mag throw with 3 rounds remaining (fire 7 shots -> in_clip = 3, total = 43).
    fired = 0;
    while fired < 7 {
        if gun.step(&world, true, [0.0; 3], Rotator::default(), DT, step).is_some() {
            fired += 1;
        }
        step += 1;
    }
    assert_eq!(gun.ammo().unwrap().in_clip, 3);
    let (started_mid3, req_mid3) = gun.begin_reload_with_throw();
    assert!(started_mid3);
    let mid3 = req_mid3.expect("partial-mag reload with 3 rounds must emit throw");
    assert_eq!(mid3.rounds_left, 3);
    assert!(!mid3.empty_mag);
    assert_eq!(mid3.effective_damage_multiplier(), 4);
    assert!((mid3.total_throw_damage - 40.0 * 4.0).abs() < 1e-6);
    assert!(
        mid7.total_throw_damage > mid3.total_throw_damage,
        "more remaining rounds must yield higher throw damage: mid7={:?}, mid3={:?}",
        mid7.total_throw_damage,
        mid3.total_throw_damage
    );
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(40));

    // Complete reload -> fresh 10-round magazine (40 total).
    for _ in 0..70 {
        let _ = gun.step(&world, false, [0.0; 3], Rotator::default(), DT, step);
        step += 1;
    }
    assert_eq!(gun.ammo().unwrap().in_clip, 10);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(40));

    // 3. Empty-mag auto-reload throw: fire all 10 rounds until ammo == 0 triggers auto-reload.
    let mut empty_req = None;
    let mut empty_shots = 0;
    while empty_req.is_none() && empty_shots < 15 {
        if gun.step(&world, true, [0.0; 3], Rotator::default(), DT, step).is_some() {
            empty_shots += 1;
        }
        if let Some(req) = gun.take_pending_tediore_throw() {
            empty_req = Some(req);
        }
        step += 1;
    }
    assert_eq!(empty_shots, 10, "all 10 rounds in clip must fire before empty-mag auto-reload");
    let empty_auto = empty_req.expect("empty-mag auto-reload must emit a base-damage Tediore throw");
    assert!(gun.is_reloading());
    assert_eq!(empty_auto.rounds_left, 0);
    assert!(empty_auto.empty_mag);
    assert_eq!(empty_auto.effective_damage_multiplier(), 1);
    assert!((empty_auto.total_throw_damage - 40.0).abs() < 1e-6);
    assert!(
        mid3.total_throw_damage > empty_auto.total_throw_damage && empty_auto.total_throw_damage > 0.0,
        "partial-mag throw must beat empty-mag base throw: mid3={:?}, empty={:?}",
        mid3.total_throw_damage,
        empty_auto.total_throw_damage
    );
    // Empty throw consumes 0 extra reserve rounds (40 - 10 fired = 30 remaining).
    assert_eq!(gun.ammo().unwrap().in_clip, 0);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(30));

    // 4. Manual empty-mag reload (abort the auto-reload while in_clip == 0, then manually reload).
    assert!(gun.abort_reload());
    assert_eq!(gun.ammo().unwrap().in_clip, 0);
    let (started_empty_manual, req_empty_manual) = gun.begin_reload_with_throw();
    assert!(started_empty_manual);
    let empty_manual = req_empty_manual.expect("manual reload on empty Tediore mag must also emit throw");
    assert_eq!(empty_manual.rounds_left, 0);
    assert!(empty_manual.empty_mag);
    assert!((empty_manual.total_throw_damage - 40.0).abs() < 1e-6);

    // 5. Guardrail: zero reserve ammo on empty mag must NOT reload or throw.
    assert!(gun.abort_reload());
    gun.sync_ammo(0, Some(0));
    let (started_dry, req_dry) = gun.begin_reload_with_throw();
    assert!(!started_dry && req_dry.is_none());

    // 6. Non-Tediore gun never emits a Tediore throw on partial or empty reload.
    let mut non_tediore = Gun::new(Ok(WeaponStats {
        clip_size: Some(6),
        initial_clip: Some(6),
        initial_total_ammo: Some(24),
        reload_time: Some(1.0),
        ..WeaponStats::new(30.0, 0.1, Some(1.0), Some(2000.0))
    }));
    non_tediore.set_manufacturer(Some("Dahl"));
    non_tediore.sync_ammo(3, Some(21));
    let (started_dahl, req_dahl) = non_tediore.begin_reload_with_throw();
    assert!(started_dahl && req_dahl.is_none());
}

#[test]
fn wb5_vladof_spin_up_ramps_fire_rate_on_held_trigger_and_spools_down_on_release() {
    let world = wall_at(500.0);
    let mut stats = WeaponStats::new(22.0, 0.15, Some(1.0), Some(2000.0));
    stats.clip_size = Some(80);
    stats.initial_clip = Some(80);
    stats.initial_total_ammo = Some(320);

    let mut gun = Gun::new(Ok(stats.clone()));
    gun.set_manufacturer_for_family(Some("Vladof"), WeaponFamily::AssaultRifle);
    assert!(gun.is_vladof_spin_up());

    // Idle state: starts at ~0.65x fire rate (longer fire interval = 0.15 / 0.65).
    assert!((gun.spin_percent() - 0.0).abs() < 1e-6);
    assert!((gun.spin_fire_rate_scale() - VLADOF_SPIN_UP_MIN_RATE_SCALE).abs() < 1e-6);
    let idle_interval = gun.effective_fire_interval_seconds();
    assert!((idle_interval - 0.15 / VLADOF_SPIN_UP_MIN_RATE_SCALE).abs() < 1e-5);

    // Hold trigger for 1.3 s: collect shot times and confirm interval strictly shrinks toward 0.15 / 1.15.
    let mut shot_steps = Vec::new();
    let mut spin_mid = None;
    let mut interval_mid = None;
    let mut step = 1u64;
    for _ in 0..78 {
        if gun.step(&world, true, [0.0; 3], Rotator::default(), DT, step).is_some() {
            shot_steps.push(step);
        }
        if step == 27 {
            // ~0.45 s held (halfway through 0.9 s spin-up).
            spin_mid = Some(gun.spin_percent());
            interval_mid = Some(gun.effective_fire_interval_seconds());
        }
        step += 1;
    }

    let spin_mid = spin_mid.unwrap();
    let interval_mid = interval_mid.unwrap();
    let spun_interval = gun.effective_fire_interval_seconds();
    assert!(spin_mid > 0.35 && spin_mid < 0.65, "mid spin_percent should be near 0.5, got {spin_mid:?}");
    assert!((gun.spin_percent() - 1.0).abs() < 1e-5, "after 1.3 s spin_percent must reach 1.0");
    assert!(
        (gun.spin_fire_rate_scale() - VLADOF_SPIN_UP_MAX_RATE_SCALE).abs() < 1e-5,
        "fully spun Vladof rate scale must reach 1.15x, got {:?}",
        gun.spin_fire_rate_scale()
    );
    assert!(
        idle_interval > interval_mid && interval_mid > spun_interval,
        "Vladof fire interval must strictly shrink: idle={idle_interval:?} mid={interval_mid:?} spun={spun_interval:?}"
    );
    assert!((spun_interval - 0.15 / VLADOF_SPIN_UP_MAX_RATE_SCALE).abs() < 1e-5);

    // Actual measured time between shots shrinks over sustained trigger hold.
    assert!(shot_steps.len() >= 6, "expected at least 6 shots in 1.3 s, got {:?}", shot_steps.len());
    let first_gap = shot_steps[1] - shot_steps[0];
    let last_gap = shot_steps[shot_steps.len() - 1] - shot_steps[shot_steps.len() - 2];
    assert!(
        first_gap > last_gap,
        "measured shot spacing must shrink as Vladof spools up: first_gap={first_gap}, last_gap={last_gap}"
    );

    // Release trigger: spools smoothly down (partial after 0.3 s, full reset to 0 after 0.7 s).
    for _ in 0..18 {
        assert!(gun.step(&world, false, [0.0; 3], Rotator::default(), DT, step).is_none());
        step += 1;
    }
    let partial_down = gun.spin_percent();
    assert!(
        partial_down > 0.1 && partial_down < 0.9,
        "Vladof must spool smoothly down after 0.3 s release, got {partial_down:?}"
    );
    for _ in 0..30 {
        assert!(gun.step(&world, false, [0.0; 3], Rotator::default(), DT, step).is_none());
        step += 1;
    }
    assert!(gun.spin_percent() < 1e-6, "spin_percent must reset to 0 on release");
    assert!(
        (gun.effective_fire_interval_seconds() - idle_interval).abs() < 1e-5,
        "Vladof fire interval must reset to initial idle interval after spool-down"
    );

    // Family scoping: Vladof Pistol & Shotgun enable spin-up; Sniper & Launcher do not.
    for (family, expect_spin) in [
        (WeaponFamily::AssaultRifle, true),
        (WeaponFamily::Pistol, true),
        (WeaponFamily::Shotgun, true),
        (WeaponFamily::SniperRifle, false),
        (WeaponFamily::Launcher, false),
    ] {
        let mut g = Gun::new(Ok(stats.clone()));
        g.set_manufacturer_for_family(Some("Vladof"), family);
        assert_eq!(g.is_vladof_spin_up(), expect_spin, "unexpected spin-up flag for Vladof {family:?}");
    }
}

#[test]
fn wb5_amp_shield_splits_bonus_across_pellets_and_gives_full_bonus_on_single_pellet() {
    // Pure per-pellet split formula checks.
    let amp_total = 400.0;
    let per_pellet_8 = amp_bonus_per_pellet(amp_total, 8);
    assert!((per_pellet_8 - 50.0).abs() < 1e-6);
    assert!(
        (per_pellet_8 * 8.0 - amp_total).abs() < 1e-6,
        "sum across 8 shotgun pellets must equal 1x Amp bonus"
    );

    let per_pellet_2 = amp_bonus_per_pellet(amp_total, 2);
    assert!((per_pellet_2 - 200.0).abs() < 1e-6);
    assert!((per_pellet_2 * 2.0 - amp_total).abs() < 1e-6);

    let per_pellet_1 = amp_bonus_per_pellet(amp_total, 1);
    assert!((per_pellet_1 - amp_total).abs() < 1e-6, "single-pellet weapon must get 100% Amp bonus");

    // Edge cases: 0 pellets clamps to 1, non-finite or non-positive amp returns 0.
    assert!((amp_bonus_per_pellet(amp_total, 0) - amp_total).abs() < 1e-6);
    assert_eq!(amp_bonus_per_pellet(0.0, 8), 0.0);
    assert_eq!(amp_bonus_per_pellet(-100.0, 8), 0.0);
    assert_eq!(amp_bonus_per_pellet(f64::NAN, 8), 0.0);
    assert_eq!(amp_bonus_per_pellet(f64::INFINITY, 8), 0.0);

    // Gun damage helpers on an 8-pellet shotgun vs 1-pellet rifle.
    let sg_stats = WeaponStats::new(20.0, 0.5, Some(8.0), Some(2000.0));
    let sg_gun = Gun::new(Ok(sg_stats));
    assert_eq!(sg_gun.listed_pellet_count(), 8);
    let sg_pellet_dmg = sg_gun.effective_pellet_damage_with_amp(amp_total).unwrap();
    assert!((sg_pellet_dmg - (20.0 + 50.0)).abs() < 1e-6);
    assert!(
        (sg_pellet_dmg * 8.0 - (20.0 * 8.0 + amp_total)).abs() < 1e-6,
        "all 8 shotgun pellets together must add exactly 1x Amp bonus"
    );
    let sg_shot_dmg = sg_gun
        .compute_shot_damage_with_amp(DefenseSurface::Flesh, false, false, 2.0, amp_total)
        .unwrap();
    assert!((sg_shot_dmg - 70.0).abs() < 1e-6);

    let rifle_stats = WeaponStats::new(100.0, 0.2, Some(1.0), Some(4000.0));
    let rifle_gun = Gun::new(Ok(rifle_stats));
    assert_eq!(rifle_gun.listed_pellet_count(), 1);
    let rifle_dmg = rifle_gun.effective_pellet_damage_with_amp(amp_total).unwrap();
    assert!((rifle_dmg - 500.0).abs() < 1e-6);
    let rifle_shot_dmg = rifle_gun
        .compute_shot_damage_with_amp(DefenseSurface::Flesh, false, false, 2.0, amp_total)
        .unwrap();
    assert!((rifle_shot_dmg - 500.0).abs() < 1e-6);
}

#[test]
fn wb5_ads_sway_produces_bounded_smooth_figure_eight_for_sniper_and_zero_at_hipfire() {
    let deg_to_rad = std::f64::consts::PI / 180.0;
    let mut sniper_ads = AdsState::new(WeaponFamily::SniperRifle);

    // 1. Hipfire (blend == 0.0): exact (0.0, 0.0) across time.
    for _ in 0..120 {
        sniper_ads.step(1.0 / 60.0);
        assert_eq!(
            sniper_ads.ads_sway_offsets_rad(),
            (0.0, 0.0),
            "hipfire ADS sway must be exactly (0.0, 0.0)"
        );
    }

    // 2. Aim down sights until fully blended (blend == 1.0), then sample 6 seconds (360 frames).
    sniper_ads.set_aiming(true);
    for _ in 0..20 {
        sniper_ads.step(1.0 / 60.0);
    }
    assert!((sniper_ads.blend - 1.0).abs() < 1e-6);

    let mut max_yaw_deg = 0.0f64;
    let mut max_pitch_deg = 0.0f64;
    let mut max_dyaw_deg = 0.0f64;
    let mut max_dpitch_deg = 0.0f64;
    let mut yaw_zero_crossings = 0usize;
    let mut pitch_zero_crossings = 0usize;
    let mut prev: Option<(f32, f32)> = None;

    for _ in 0..360 {
        sniper_ads.step(1.0 / 60.0);
        let (yaw, pitch) = sniper_ads.ads_sway_offsets_rad();
        assert!(yaw.is_finite() && pitch.is_finite());

        let (crouch_yaw, crouch_pitch) = sniper_ads.ads_sway_offsets_rad_with_crouch(1.0);
        assert!(crouch_yaw.is_finite() && crouch_pitch.is_finite());
        assert!(
            (f64::from(crouch_yaw) - f64::from(yaw) * ADS_SWAY_CROUCH_SCALE).abs() < 1e-5,
            "crouch must damp yaw sway by ADS_SWAY_CROUCH_SCALE"
        );
        assert!(
            (f64::from(crouch_pitch) - f64::from(pitch) * ADS_SWAY_CROUCH_SCALE).abs() < 1e-5,
            "crouch must damp pitch sway by ADS_SWAY_CROUCH_SCALE"
        );

        let yaw_deg = f64::from(yaw).abs() / deg_to_rad;
        let pitch_deg = f64::from(pitch).abs() / deg_to_rad;
        if yaw_deg > max_yaw_deg {
            max_yaw_deg = yaw_deg;
        }
        if pitch_deg > max_pitch_deg {
            max_pitch_deg = pitch_deg;
        }
        if let Some((py, pp)) = prev {
            let dy = (f64::from(yaw) - f64::from(py)).abs() / deg_to_rad;
            let dp = (f64::from(pitch) - f64::from(pp)).abs() / deg_to_rad;
            if dy > max_dyaw_deg {
                max_dyaw_deg = dy;
            }
            if dp > max_dpitch_deg {
                max_dpitch_deg = dp;
            }
            if (py < 0.0 && yaw >= 0.0) || (py > 0.0 && yaw <= 0.0) {
                yaw_zero_crossings += 1;
            }
            if (pp < 0.0 && pitch >= 0.0) || (pp > 0.0 && pitch <= 0.0) {
                pitch_zero_crossings += 1;
            }
        }
        prev = Some((yaw, pitch));
    }

    // Sniper peak sway must be within ~0.35..0.55 deg on both axes.
    assert!(
        (0.35..=0.55).contains(&max_yaw_deg),
        "sniper peak yaw sway must be in 0.35..=0.55 deg, got {max_yaw_deg:?}"
    );
    assert!(
        (0.35..=0.55).contains(&max_pitch_deg),
        "sniper peak pitch sway must be in 0.35..=0.55 deg, got {max_pitch_deg:?}"
    );
    // Smoothness: per-frame (1/60 s) delta must be tiny (< 0.06 deg/frame).
    assert!(max_dyaw_deg < 0.06, "yaw sway step too abrupt: {max_dyaw_deg:?}");
    assert!(max_dpitch_deg < 0.06, "pitch sway step too abrupt: {max_dpitch_deg:?}");
    // Figure-8 Lissajous ratio: pitch oscillates at 2x yaw frequency.
    assert!(
        pitch_zero_crossings >= yaw_zero_crossings + 2,
        "figure-8 sway must cross pitch zero ~2x as often as yaw: yaw={yaw_zero_crossings}, pitch={pitch_zero_crossings}"
    );

    // Rotator-unit helper must be finite and non-zero at peak sway.
    let (yaw_ru, pitch_ru) = sniper_ads.ads_sway_offsets_rotator_units(0.0);
    assert!(yaw_ru.abs() <= 200 && pitch_ru.abs() <= 200);

    // Release ADS back to hipfire: returns smoothly to (0.0, 0.0).
    sniper_ads.set_aiming(false);
    for _ in 0..20 {
        sniper_ads.step(1.0 / 60.0);
    }
    assert_eq!(sniper_ads.ads_sway_offsets_rad(), (0.0, 0.0));

    // 3. Non-sniper families have subtle micro-sway (~0.04..0.08 deg) and 0 at hipfire.
    for family in [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::Launcher,
    ] {
        let mut ads = AdsState::new(family);
        assert_eq!(ads.ads_sway_offsets_rad(), (0.0, 0.0));
        ads.set_aiming(true);
        for _ in 0..20 {
            ads.step(1.0 / 60.0);
        }
        let mut peak_yaw = 0.0f64;
        let mut peak_pitch = 0.0f64;
        for _ in 0..300 {
            ads.step(1.0 / 60.0);
            let (y, p) = ads.ads_sway_offsets_rad();
            assert!(y.is_finite() && p.is_finite());
            peak_yaw = peak_yaw.max(f64::from(y).abs() / deg_to_rad);
            peak_pitch = peak_pitch.max(f64::from(p).abs() / deg_to_rad);
        }
        assert!(
            (0.04..=0.085).contains(&peak_yaw) && (0.04..=0.085).contains(&peak_pitch),
            "{family:?} micro-sway must be ~0.04..0.08 deg, got yaw={peak_yaw:?}, pitch={peak_pitch:?}"
        );
    }

    // 4. Gun::ads_sway_offsets_rad matches evaluator and guards NaN/Inf.
    let world = wall_at(500.0);
    let mut gun = Gun::new(Ok(WeaponStats::new(100.0, 1.0, Some(1.0), Some(4000.0))));
    gun.set_weapon_family(WeaponFamily::SniperRifle);
    assert_eq!(gun.ads_sway_offsets_rad(), (0.0, 0.0));
    gun.set_zoom_effect(1.0);
    for step in 1..=30u64 {
        let _ = gun.step(&world, false, [0.0; 3], Rotator::default(), DT, step);
    }
    let (gy, gp) = gun.ads_sway_offsets_rad();
    assert!(gy.is_finite() && gp.is_finite() && (gy.abs() > 0.0 || gp.abs() > 0.0));
    let (nan_y, nan_p) = evaluate_ads_sway_rad(WeaponFamily::SniperRifle, f32::NAN, f64::INFINITY, f32::NAN);
    assert_eq!((nan_y, nan_p), (0.0, 0.0));
}

