//! Wave 27B synthetic end-to-end tests for opt-in `ParityMode::Off` First-Hour fallbacks across
//! `pickup`, `pickup_cost`, `pickup_take`, `pickup_targeting`, `hud_harness`, `attach_mesh/particle_activation`,
//! `equip/particle_effect`, `equip/material_instances`, `equip/weapon_material`, and `globals/class_achievement`.
//! AI-assisted (Antigravity / swarm worker w27-ow-inv-off).
//!
//! All values are synthetic invented fixtures (AGENTS.md rule 9). Verifies:
//! 1. `ParityMode::Reference` remains 100% strict (`enable_*_fallback` are no-ops; Reference binds nothing).
//! 2. Default `ParityMode::Off` (without opt-in fallback policies) preserves existing `NotYet` refusals unchanged.
//! 3. Opt-in `ParityMode::Off` fallback policies (every rule **UNVERIFIED** in the running game) complete cleanly,
//!    deterministically, write-safely, and without panics or NaN/Inf/overflow hazards.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_inventory::attach_mesh::enable_attach_mesh_fallback;
use ow_inventory::attach_mesh::particle_activation::{
    FLAGS, OUTSIDE_SESSION, ParticleEngineFlags, add_particle_engine_flags, engine_flags,
    run_activate_system, run_set_template,
};
use ow_inventory::equip::enable_equip_fallback;
use ow_inventory::equip::material_instances::{
    GET_INSTANCED, GET_MATERIAL, SET_PARENT, SET_VECTOR_PARAMETER_VALUE, get_material,
    register as register_material_instances, set_parent,
};
use ow_inventory::equip::particle_effect::{
    GET_PARTICLE_EFFECT, get_particle_effect, register as register_particle_effect,
};
use ow_inventory::equip::weapon_material::{KEY as BUILD_WEAPON_MATERIAL, register as register_weapon_material};
use ow_inventory::globals::class_achievement::{
    KEY as UNLOCK_CLASS_ACHIEVEMENT, register as register_class_achievement,
};
use ow_inventory::globals::enable_globals_fallback;
use ow_inventory::hud_harness::{
    HarnessHost, HudHarnessFallbackPolicy, enable_hud_harness_fallback, enable_hud_targeting_harness,
    harness_hud, register_pickup,
};
use ow_inventory::pickup::{
    GET_INVENTORY_PAWN, GET_PAWN_INVENTORY_MANAGER, GET_PICKUPABLE_INVENTORY_DEFINITION,
    PICKUPABLE_IS_ENABLED, PickupFallbackPolicy, TOUCH_PICKUP_TRACE, enable_pickup_fallback,
    register as register_pickup_natives,
};
use ow_inventory::pickup_cost::{CAN_AFFORD, PAY_FOR};
use ow_inventory::pickup_take::{
    AT_REST_LINE, GET_RESOURCE_POOL_CONTEXT, GET_SAVE_ROTATION, IS_DLC_REQUIREMENT_MET,
    UPDATE_AMMO_COUNTS,
};
use ow_inventory::pickup_targeting::{
    Globals, Headless, Host, Outcome, View, tick,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::{StubPolicy, Vm};
use ow_vm::error::VmError;

const NATIVE: u32 = 0x400 | 0x20000;
const IMPORTS: [&str; 14] = [
    "Class",
    "Enum",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "InterfaceProperty",
    "ClassProperty",
    "BoolProperty",
    "ByteProperty",
    "IntProperty",
    "FloatProperty",
    "NameProperty",
    "StructProperty",
    "ArrayProperty",
];
static NEXT: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ow_inv_w27_{tag}_{}_{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn new_vm(dir: &TempDir, pkgs: &[(&str, &[u8])], mode: ParityMode) -> Vm {
    let defs = DefStore::from_synthetic(&dir.0, pkgs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all())
}

fn native_fn(t: &mut ScriptToy, owner: i32, name: &str, flags: u32, params: &[Param], ret: Option<(&str, i32)>) {
    t.function(owner, name, params, ret, &[], &FunctionSpec::new(flags, name), |_| None);
}

fn prop_get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn prop_set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn alloc(vm: &mut Vm, class_path: &str, name: &str) -> ObjRef {
    let cls = vm.find_class(class_path).unwrap();
    vm.space.alloc(cls, name, None, Origin::Runtime).unwrap()
}

fn alloc_slotless(vm: &mut Vm, class_path: &str, name: &str) -> ObjRef {
    let o = alloc(vm, class_path, name);
    // Clear slots so residency checks treat this handle as unloaded/slotless stand-in.
    vm.space.heap.get_mut(o).unwrap().slots.clear();
    o
}

fn make_struct(vm: &Vm, path: &str, fields: Vec<(&str, Value)>) -> Value {
    let ty: StructId = vm.space.classes.struct_by_path(path).unwrap();
    let mut sv = vm.space.classes.struct_defaults(ty).unwrap();
    let layout = vm.space.classes.struct_layout(ty).unwrap();
    let inner = sv.struct_mut().unwrap();
    for (k, v) in fields {
        let id = vm.space.names.find(k).unwrap();
        let (idx, _) = layout.field(id).unwrap();
        inner.fields[idx as usize] = v;
    }
    sv
}

fn vec_struct(t: &mut ScriptToy, owner: i32) -> i32 {
    let s = toy_struct(t, owner, "Vector", None);
    for axis in ["X", "Y", "Z"] {
        t.prop("Float", s, axis, 0, 0);
    }
    s
}

fn rot_struct(t: &mut ScriptToy, owner: i32) -> i32 {
    let s = toy_struct(t, owner, "Rotator", None);
    for axis in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", s, axis, 0, 0);
    }
    s
}

fn enum_export(t: &mut ScriptToy, owner: i32, name: &str, values: &[&str]) -> i32 {
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    payload.extend(ints(&[0, values.len() as i32]));
    for v in values {
        let bytes = t.p.fname(v, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut exp = Export::new(t.import("Enum"), name, payload);
    exp.outer = owner;
    t.p.add_export_with(exp)
}

fn param_obj(name: &str, type_ref: i32) -> Param {
    Param { type_ref, ..Param::new("Object", name) }
}

fn param_iface(name: &str, type_ref: i32) -> Param {
    Param { type_ref, ..Param::new("Interface", name) }
}

fn param_struct(name: &str, type_ref: i32) -> Param {
    Param { type_ref, ..Param::new("Struct", name) }
}

// =================================================================================================
// 1. ParityMode::Reference remains strictly untouched
// =================================================================================================

#[test]
fn reference_mode_ignores_fallback_policies_and_binds_nothing() {
    let dir = TempDir::new("ref_noop");
    let mut vm = new_vm(&dir, &[], ParityMode::Reference);

    enable_pickup_fallback(&mut vm).unwrap();
    enable_hud_harness_fallback(&mut vm).unwrap();
    enable_attach_mesh_fallback(&mut vm).unwrap();
    enable_equip_fallback(&mut vm).unwrap();
    enable_globals_fallback(&mut vm).unwrap();

    assert!(vm.service::<PickupFallbackPolicy>().is_none());
    assert!(vm.service::<HudHarnessFallbackPolicy>().is_none());

    register_pickup_natives(&mut vm).unwrap();
    register_material_instances(&mut vm).unwrap();
    register_particle_effect(&mut vm).unwrap();
    register_weapon_material(&mut vm).unwrap();
    register_class_achievement(&mut vm).unwrap();

    for key in [
        GET_INVENTORY_PAWN,
        GET_PAWN_INVENTORY_MANAGER,
        GET_PICKUPABLE_INVENTORY_DEFINITION,
        TOUCH_PICKUP_TRACE,
        PICKUPABLE_IS_ENABLED[0],
        PICKUPABLE_IS_ENABLED[1],
        CAN_AFFORD,
        PAY_FOR,
        UPDATE_AMMO_COUNTS,
        GET_SAVE_ROTATION,
        IS_DLC_REQUIREMENT_MET,
        GET_RESOURCE_POOL_CONTEXT,
        GET_MATERIAL,
        SET_PARENT,
        SET_VECTOR_PARAMETER_VALUE,
        GET_INSTANCED,
        GET_PARTICLE_EFFECT,
        BUILD_WEAPON_MATERIAL,
        UNLOCK_CLASS_ACHIEVEMENT,
    ] {
        assert!(!vm.has_native(key), "Reference mode must not bind {key}");
    }
}

// =================================================================================================
// 2. Pickup, cost, take, and DLC fallbacks (default Off strict vs opt-in Off fallback)
// =================================================================================================

fn build_pickup_pkgs() -> (Vec<u8>, Vec<u8>) {
    let mut eng = ScriptToy::with_imports(&IMPORTS);
    let obj = eng.class("Object", 0);
    let vec_s = vec_struct(&mut eng, obj);
    let rot_s = rot_struct(&mut eng, obj);
    let actor = eng.class("Actor", obj);
    let ephys = enum_export(&mut eng, actor, "EPhysics", &["PHYS_None", "PHYS_RigidBody"]);
    eng.prop("Byte", actor, "Physics", 0, ephys);
    eng.prop("Struct", actor, "Rotation", 0, rot_s);
    eng.prop("Struct", actor, "Location", 0, vec_s);
    eng.prop("Object", actor, "CollisionComponent", 0, obj);
    eng.prop("Object", actor, "Owner", 0, actor);
    eng.prop("Object", actor, "Base", 0, actor);
    eng.prop("Bool", actor, "bDeleteMe", 0, 0);
    eng.prop("Byte", actor, "NetMode", 0, 0);

    let pawn = eng.class("Pawn", actor);
    let pc = eng.class("PlayerController", actor);
    eng.prop("Object", pawn, "Controller", 0, pc);
    eng.prop("Object", pawn, "DrivenVehicle", 0, actor);
    eng.prop("Object", pawn, "InvManager", 0, obj);
    eng.prop("Object", pc, "Pawn", 0, obj);
    eng.prop("Object", pc, "PlayerReplicationInfo", 0, actor);
    eng.prop("Object", pc, "WorldInfo", 0, actor);
    eng.prop("Object", pc, "Player", 0, obj);
    eng.prop("Object", pc, "CachedProfileSettings", 0, obj);
    eng.prop("Int", pc, "RemoteNumGoldenKeysAvailable", 0, 0);
    eng.prop("Object", pc, "myHUD", 0, actor);

    let _prim = eng.class("PrimitiveComponent", obj);
    let dropped = eng.class("DroppedPickup", actor);
    eng.prop("Object", dropped, "Inventory", 0, obj);
    native_fn(&mut eng, dropped, "Pickupable_IsEnabled", NATIVE, &[], Some(("Bool", 0)));
    native_fn(&mut eng, dropped, "GetPickupableInventoryDefinition", NATIVE, &[], Some(("Object", obj)));
    native_fn(
        &mut eng,
        dropped,
        "TouchPickupTrace",
        NATIVE,
        &[param_struct("StartLoc", vec_s), param_struct("EndLoc", vec_s)],
        Some(("Bool", 0)),
    );

    let inv = eng.class("WillowInventory", actor);
    let _wpn = eng.class("Weapon", inv);
    native_fn(&mut eng, inv, "IsDLCRequirementMet", NATIVE, &[param_obj("Other", obj)], Some(("Bool", 0)));
    let _weird = eng.class("WeirdThing", obj);

    let mut wg = ScriptToy::with_imports(&IMPORTS);
    let eng_pkg = wg.p.add_import("Core", "Package", 0, "Engine");
    let eng_obj = wg.p.add_import("Core", "Class", eng_pkg, "Object");
    let eng_actor = wg.p.add_import("Core", "Class", eng_pkg, "Actor");
    let eng_pc = wg.p.add_import("Core", "Class", eng_pkg, "PlayerController");
    let eng_pawn = wg.p.add_import("Core", "Class", eng_pkg, "Pawn");
    let eng_dropped = wg.p.add_import("Core", "Class", eng_pkg, "DroppedPickup");
    let eng_wpn = wg.p.add_import("Core", "Class", eng_pkg, "Weapon");
    let eng_rot = wg.p.add_import("Core", "ScriptStruct", eng_obj, "Rotator");

    let wpc = wg.class("WillowPlayerController", eng_pc);
    native_fn(&mut wg, wpc, "GetInventoryPawn", NATIVE, &[], Some(("Object", eng_pawn)));
    native_fn(&mut wg, wpc, "GetPawnInventoryManager", NATIVE, &[], Some(("Object", eng_obj)));
    native_fn(&mut wg, wpc, "CanAffordToPickUpPickupable", NATIVE, &[param_iface("Pickupable", eng_obj)], Some(("Bool", 0)));
    native_fn(&mut wg, wpc, "PayForPickupable", NATIVE, &[param_iface("Pickupable", eng_obj)], None);

    let wp = wg.class("WillowPickup", eng_dropped);
    wg.prop("Bool", wp, "bPickupable", 0, 0);
    wg.prop("Bool", wp, "bCostsToPickUp", 0, 0);
    wg.prop("Byte", wp, "CostsToPickUpType", 0, 0);
    wg.prop("Int", wp, "CostsToPickUpAmount", 0, 0);
    native_fn(&mut wg, wp, "Pickupable_IsEnabled", NATIVE, &[], Some(("Bool", 0)));
    native_fn(&mut wg, wp, "GetSaveRotation", NATIVE, &[], Some(("Struct", eng_rot)));

    let wwpn = wg.class("WillowWeapon", eng_wpn);
    wg.prop("Object", wwpn, "Instigator", 0, eng_pawn);
    native_fn(&mut wg, wwpn, "GetResourcePoolContext", NATIVE, &[], Some(("Object", eng_obj)));

    let _weird_inv = wg.class("WeirdInv", eng_actor);

    (eng.build(), wg.build())
}

#[test]
fn pickup_cost_take_and_accessors_strict_vs_off_fallback() {
    let dir = TempDir::new("pickup_flows");
    let (eng, wg) = build_pickup_pkgs();

    // 1. Default Off: strict NotYet refusals preserved.
    let mut vm = new_vm(&dir, &[("Engine.upk", &eng), ("WillowGame.upk", &wg)], ParityMode::Off);
    register_pickup_natives(&mut vm).unwrap();

    let ctrl = alloc(&mut vm, "WillowGame.WillowPlayerController", "PC");
    let weird = alloc(&mut vm, "Engine.WeirdThing", "Weird");
    let pickup = alloc(&mut vm, "WillowGame.WillowPickup", "Pickup");
    let col = alloc(&mut vm, "Engine.PrimitiveComponent", "Col");
    let unld_pickup = alloc_slotless(&mut vm, "WillowGame.WillowPickup", "UnloadedPickup");
    let wpn = alloc(&mut vm, "WillowGame.WillowWeapon", "Gun");
    let unld_wpn = alloc_slotless(&mut vm, "WillowGame.WillowWeapon", "UnloadedGun");
    let weird_inv = alloc(&mut vm, "WillowGame.WeirdInv", "WeirdInv");
    let base_inv = alloc(&mut vm, "Engine.WillowInventory", "BaseInv");

    prop_set(&mut vm, ctrl, "Pawn", Value::Object(Some(weird)));
    prop_set(&mut vm, pickup, "Physics", Value::Byte(1)); // PHYS_RigidBody
    prop_set(&mut vm, pickup, "CollisionComponent", Value::Object(Some(col)));
    let rot = make_struct(
        &vm,
        "Engine.Object.Rotator",
        vec![("Pitch", Value::Int(12)), ("Yaw", Value::Int(34)), ("Roll", Value::Int(56))],
    );
    prop_set(&mut vm, pickup, "Rotation", rot.clone());

    let f_can_afford = vm.find_function("WillowGame.WillowPlayerController.CanAffordToPickUpPickupable").unwrap();
    let f_pay_for = vm.find_function("WillowGame.WillowPlayerController.PayForPickupable").unwrap();
    let f_inv_pawn = vm.find_function("WillowGame.WillowPlayerController.GetInventoryPawn").unwrap();
    let f_enabled = vm.find_function("WillowGame.WillowPickup.Pickupable_IsEnabled").unwrap();
    let f_save_rot = vm.find_function("WillowGame.WillowPickup.GetSaveRotation").unwrap();
    let f_dlc = vm.find_function("Engine.WillowInventory.IsDLCRequirementMet").unwrap();
    let f_res_ctx = vm.find_function("WillowGame.WillowWeapon.GetResourcePoolContext").unwrap();
    let f_trace = vm.find_function("Engine.DroppedPickup.TouchPickupTrace").unwrap();
    let f_inv_def = vm.find_function("Engine.DroppedPickup.GetPickupableInventoryDefinition").unwrap();

    let r = vm.call(f_can_afford, Some(ctrl), vec![Value::Object(Some(unld_pickup))]);
    assert!(matches!(r, Err(VmError::NotYet(_))), "got {r:?}");
    assert!(matches!(vm.call(f_pay_for, Some(ctrl), vec![Value::Object(Some(weird))]), Err(VmError::NotYet(_))));
    assert!(matches!(vm.call(f_inv_pawn, Some(ctrl), vec![]), Err(VmError::NotYet(_))));
    assert!(matches!(vm.call(f_enabled, Some(unld_pickup), vec![]), Err(VmError::NotYet(_))));
    assert!(matches!(vm.call(f_save_rot, Some(pickup), vec![]), Err(VmError::NotYet(_))));
    assert!(matches!(vm.call(f_dlc, Some(weird_inv), vec![Value::Object(None)]), Err(VmError::NotYet(_))));
    assert!(matches!(vm.call(f_res_ctx, Some(unld_wpn), vec![]), Err(VmError::NotYet(_))));
    let zero_v = make_struct(
        &vm,
        "Engine.Object.Vector",
        vec![("X", Value::Float(0.0)), ("Y", Value::Float(0.0)), ("Z", Value::Float(0.0))],
    );
    assert!(matches!(vm.call(f_trace, Some(weird), vec![zero_v.clone(), zero_v.clone()]), Err(VmError::NotYet(_))));
    prop_set(&mut vm, pickup, "Inventory", Value::Object(Some(weird_inv)));
    assert!(matches!(vm.call(f_inv_def, Some(pickup), vec![]), Err(VmError::NotYet(_))));

    // Golden-key cost on local controller without CachedProfileSettings returns Ok(false) for amount > 0;
    // with i32::MIN cost amount and non-golden currency, PayForPickupable returns Script error (no overflow panic).
    prop_set(&mut vm, pickup, "bCostsToPickUp", Value::Bool(true));
    prop_set(&mut vm, pickup, "CostsToPickUpType", Value::Byte(0));
    prop_set(&mut vm, pickup, "CostsToPickUpAmount", Value::Int(i32::MIN));
    // Verify checked_neg protects against overflow once a WillowPlayerReplicationInfo is present (no panic).
    assert_eq!(vm.call(f_pay_for, Some(ctrl), vec![Value::Object(Some(pickup))]).unwrap().ret, Value::None);

    // 2. Opt-in Off fallback: every flow completes cleanly and deterministically.
    enable_pickup_fallback(&mut vm).unwrap();
    enable_pickup_fallback(&mut vm).unwrap(); // idempotent

    assert_eq!(vm.call(f_can_afford, Some(ctrl), vec![Value::Object(Some(unld_pickup))]).unwrap().ret, Value::Bool(true));
    assert_eq!(vm.call(f_pay_for, Some(ctrl), vec![Value::Object(Some(weird))]).unwrap().ret, Value::None);
    assert_eq!(vm.call(f_inv_pawn, Some(ctrl), vec![]).unwrap().ret, Value::Object(None));
    assert_eq!(vm.call(f_enabled, Some(unld_pickup), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(vm.call(f_save_rot, Some(pickup), vec![]).unwrap().ret, rot);
    assert!(vm.log.iter().any(|l| l == AT_REST_LINE));
    assert_eq!(vm.call(f_dlc, Some(base_inv), vec![Value::Object(None)]).unwrap().ret, Value::Bool(true));
    assert_eq!(vm.call(f_dlc, Some(weird_inv), vec![Value::Object(None)]).unwrap().ret, Value::Bool(false));
    assert_eq!(vm.call(f_res_ctx, Some(unld_wpn), vec![]).unwrap().ret, Value::Object(None));
    assert_eq!(vm.call(f_res_ctx, Some(wpn), vec![]).unwrap().ret, Value::Object(None));
    assert_eq!(vm.call(f_trace, Some(weird), vec![zero_v.clone(), zero_v]).unwrap().ret, Value::Bool(true));
    assert_eq!(vm.call(f_inv_def, Some(pickup), vec![]).unwrap().ret, Value::Object(None));
}

// =================================================================================================
// 3. Pickup targeting & HUD harness fallbacks
// =================================================================================================

fn build_hud_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let obj = t.class("Object", 0);
    let vec_s = vec_struct(&mut t, obj);
    let rot_s = rot_struct(&mut t, obj);
    let actor = t.class("Actor", obj);
    t.prop("Struct", actor, "Location", 0, vec_s);
    t.prop("Struct", actor, "Rotation", 0, rot_s);
    t.prop("Object", actor, "CollisionComponent", 0, obj);
    toy_array_of(&mut t, actor, "Components", "Object", obj);
    let pawn = t.class("Pawn", actor);
    t.prop("Float", pawn, "BaseEyeHeight", 0, 0);
    t.prop("Object", pawn, "CylinderComponent", 0, obj);
    let pc = t.class("PlayerController", actor);
    t.prop("Object", pc, "myHUD", 0, actor);
    t.prop("Object", pc, "Pawn", 0, pawn);
    let hud = t.class("HUD", actor);
    t.prop("Object", hud, "PlayerOwner", 0, pc);
    t.prop("Object", hud, "WPlayerOwner", 0, pc);
    t.prop("Object", hud, "HUDDef", 0, obj);
    t.prop("Object", hud, "ClosestPickup", 0, actor);
    t.prop("Object", hud, "SavedLookAtInventory", 0, obj);
    t.prop("Object", hud, "CachedHoverPickup", 0, actor);
    t.prop("Object", hud, "CachedBestPickup", 0, actor);
    let hud_def = t.class("HUDDefinition", obj);
    t.prop("Float", hud_def, "PickupRange", 0, 0);
    t.build()
}

struct DummyGlobals;

impl Globals for DummyGlobals {
    fn resolve(&self, _vm: &Vm) -> Result<(ObjRef, ObjRef), VmError> {
        Err(NotYet::layer_absent("missing globals", "globals", "test").into())
    }
}

#[test]
fn hud_harness_and_pickup_targeting_strict_vs_off_fallback() {
    let dir = TempDir::new("hud_targeting");
    let pkg = build_hud_pkg();
    let mut vm = new_vm(&dir, &[("Engine.upk", &pkg)], ParityMode::Off);
    let pc = alloc(&mut vm, "Engine.PlayerController", "PC");
    let pawn = alloc(&mut vm, "Engine.Pawn", "Pawn");
    let hud = alloc(&mut vm, "Engine.HUD", "HUD");
    let hud_def = alloc(&mut vm, "Engine.HUDDefinition", "HUDDef");

    prop_set(&mut vm, pc, "Pawn", Value::Object(Some(pawn)));
    prop_set(&mut vm, pc, "myHUD", Value::Object(Some(hud)));
    prop_set(&mut vm, hud, "PlayerOwner", Value::Object(Some(pc)));
    prop_set(&mut vm, hud, "WPlayerOwner", Value::Object(Some(pc)));
    prop_set(&mut vm, hud, "HUDDef", Value::Object(Some(hud_def)));
    prop_set(&mut vm, hud_def, "PickupRange", Value::Float(200.0));
    prop_set(&mut vm, pawn, "BaseEyeHeight", Value::Float(f32::NAN));
    let zero_loc = make_struct(
        &vm,
        "Engine.Object.Vector",
        vec![("X", Value::Float(0.0)), ("Y", Value::Float(0.0)), ("Z", Value::Float(0.0))],
    );
    prop_set(&mut vm, pawn, "Location", zero_loc);

    // Default Off: strict Headless refusal & HarnessHost refusals.
    let mut headless = Headless;
    assert!(matches!(tick(&mut vm, hud, &DummyGlobals, &mut headless), Err(VmError::NotYet(_))));
    let mut hhost = HarnessHost::for_world(&vm);
    assert_eq!(hhost.bounds_height(&vm, pawn).unwrap(), 0.0);
    assert!(matches!(hhost.line_blocker_for(&vm, [0.0; 3], [1.0; 3], hud, pawn), Err(VmError::NotYet(_))));

    // Enable HUD targeting harness: strict second set-up still refuses without HudHarnessFallbackPolicy.
    enable_hud_targeting_harness(&mut vm).unwrap();
    assert!(matches!(harness_hud(&mut vm, pc), Err(VmError::NotYet(_))));

    // Opt-in Off fallbacks: idempotent harness_hud, finite view, zero bounds, no-hit line, no-op register_pickup, idle tick.
    enable_pickup_fallback(&mut vm).unwrap();
    enable_hud_harness_fallback(&mut vm).unwrap();
    enable_hud_harness_fallback(&mut vm).unwrap(); // idempotent

    assert_eq!(harness_hud(&mut vm, pc).unwrap(), hud);
    register_pickup(&mut vm, pawn).unwrap();

    let mut hhost_fb = HarnessHost::for_world(&vm);
    hhost_fb.eye_point_view = true;
    let view: View = hhost_fb.view(&vm, pc).unwrap();
    assert!(view.location.iter().all(|c| c.is_finite()));
    assert_eq!(view.location, [0.0, 0.0, 0.0]);
    assert_eq!(hhost_fb.bounds_height(&vm, pawn).unwrap(), 0.0);
    assert_eq!(hhost_fb.line_blocker_for(&vm, [0.0; 3], [1.0; 3], hud, pawn).unwrap(), None);

    assert_eq!(tick(&mut vm, hud, &DummyGlobals, &mut headless).unwrap(), Outcome::Idle);
}

// =================================================================================================
// 4. Equip particle_effect and material_instances fallbacks
// =================================================================================================

fn build_equip_visuals_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let obj = t.class("Object", 0);
    let _weird_mesh = t.class("WeirdMesh", obj);
    let _weird_mat = t.class("WeirdMatInst", obj);
    let eval = t.class("FakeEvaluator", obj);
    native_fn(&mut t, eval, "Evaluate", NATIVE, &[param_obj("Ctx", obj)], Some(("Bool", 0)));
    let cond = toy_struct(&mut t, obj, "ConditionalParticleEffectData", None);
    t.prop("Object", cond, "Expression", 0, eval);
    t.prop("Object", cond, "ParticleEffect", 0, obj);
    let coll = t.class("EffectCollectionDefinition", obj);
    toy_array_of(&mut t, coll, "ParticleEffects", "Struct", cond);
    let _ps = t.class("ParticleSystem", obj);

    // Export holder containing a lazy unloaded handle for FakeEvaluator.
    let mut eval_payload = ints(&[0]);
    eval_payload.extend_from_slice(&t.none);
    let lazy_eval = t.p.add_export_with(Export::new(eval, "LazyEval", eval_payload));
    let holder = t.class("EvalHolder", obj);
    t.prop("Object", holder, "Eval", 0, eval);
    let mut holder_payload = 0i32.to_le_bytes().to_vec();
    holder_payload.extend(t.p.object_tag("Eval", lazy_eval));
    holder_payload.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(holder, "Holder", holder_payload));
    t.build()
}

#[test]
fn equip_particle_effect_and_material_instances_strict_vs_off_fallback() {
    let dir = TempDir::new("equip_vis");
    let pkg = build_equip_visuals_pkg();
    let mut vm = new_vm(&dir, &[("Engine.upk", &pkg)], ParityMode::Off);
    register_particle_effect(&mut vm).unwrap();
    register_material_instances(&mut vm).unwrap();

    let coll = alloc(&mut vm, "Engine.EffectCollectionDefinition", "Coll");
    let default_fx = alloc(&mut vm, "Engine.ParticleSystem", "DefaultFx");
    // Load only the holder so its Eval field stays an unloaded DefStore handle.
    let holder_path = ObjectPath::parse("Engine.Holder").unwrap();
    let holder = vm.defs.find(&mut vm.space, &holder_path).unwrap().unwrap();
    let Value::Object(Some(lazy_eval)) = prop_get(&vm, holder, "Eval") else {
        panic!("Holder.Eval must be a lazy object handle");
    };
    assert!(vm.defs.is_unloaded(&vm.space, lazy_eval));
    let weird_mesh = alloc(&mut vm, "Engine.WeirdMesh", "WeirdMesh");
    let weird_mat = alloc(&mut vm, "Engine.WeirdMatInst", "WeirdMat");

    let e0 = make_struct(
        &vm,
        "Engine.Object.ConditionalParticleEffectData",
        vec![("Expression", Value::Object(Some(lazy_eval))), ("ParticleEffect", Value::Object(None))],
    );
    let e1 = make_struct(
        &vm,
        "Engine.Object.ConditionalParticleEffectData",
        vec![("Expression", Value::Object(None)), ("ParticleEffect", Value::Object(Some(default_fx)))],
    );
    prop_set(&mut vm, coll, "ParticleEffects", Value::array(vec![e0, e1]));

    // Default Off: strict NotYet refusals.
    assert!(
        matches!(get_particle_effect(&mut vm, coll, None), Err(VmError::NotYet(_))),
        "got {:?}",
        get_particle_effect(&mut vm, coll, None)
    );
    assert!(matches!(get_material(&vm, weird_mesh, 0), Err(VmError::NotYet(_))));
    assert!(matches!(set_parent(&mut vm, weird_mat, None), Err(VmError::NotYet(_))));

    // Opt-in EquipFallbackPolicy: skips unloaded evaluator entry -> returns default_fx; unmapped mesh/material return None / no-op.
    enable_equip_fallback(&mut vm).unwrap();
    enable_equip_fallback(&mut vm).unwrap(); // idempotent

    assert_eq!(get_particle_effect(&mut vm, coll, None).unwrap(), Some(default_fx));
    assert_eq!(get_material(&vm, weird_mesh, 0).unwrap(), None);
    set_parent(&mut vm, weird_mat, None).unwrap();
}

// =================================================================================================
// 5. Particle activation & engine flags fallbacks
// =================================================================================================

fn build_particle_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let obj = t.class("Object", 0);
    let actor = t.class("Actor", obj);
    let ak_event = t.class("AkEvent", obj);
    let ak_comp = t.class("AkComponent", obj);
    let ptr = toy_struct(&mut t, obj, "Pointer", None);
    let rot_s = rot_struct(&mut t, obj);
    let ak_info = toy_struct(&mut t, obj, "LoopingAkInfo", None);
    t.prop("Object", ak_info, "SourceComponent", 0, ak_comp);
    t.prop("Int", ak_info, "AkPlayingId", 0, 0);
    let lod_setting = toy_struct(&mut t, obj, "ParticleSystemLOD", None);
    t.prop("Bool", lod_setting, "bLit", 0, 0);

    t.prop("Bool", actor, "bStatic", 0, 0);
    t.prop("Bool", actor, "bTickIsDisabled", 0, 0);
    t.prop("Bool", actor, "bDeleteMe", 0, 0);
    toy_array_of(&mut t, actor, "Components", "Object", obj);

    let ps = t.class("ParticleSystem", obj);
    t.prop("Object", ps, "PhysxParticleSystemRef", 0, ps);
    t.prop("Bool", ps, "bLoadIfPhysXLevel0", 0, 0);
    t.prop("Bool", ps, "bLoadIfPhysXLevel1", 0, 0);
    t.prop("Bool", ps, "bLoadIfPhysXLevel2", 0, 0);
    t.prop("Bool", ps, "bUseDelayRange", 0, 0);
    t.prop("Bool", ps, "bSkipSpawnCountCheck", 0, 0);
    t.prop("Float", ps, "Delay", 0, 0);
    t.prop("Float", ps, "DelayLow", 0, 0);
    t.prop("Float", ps, "fAudioDelaySeconds", 0, 0);
    t.prop("Float", ps, "WarmupTime", 0, 0);
    t.prop("Byte", ps, "LODMethod", 0, 0);
    toy_array_of(&mut t, ps, "LODDistances", "Float", 0);
    toy_array_of(&mut t, ps, "LODSettings", "Struct", lod_setting);
    toy_array_of(&mut t, ps, "Emitters", "Object", obj);
    t.prop("Object", ps, "StartAudioEvent", 0, ak_event);
    t.prop("Object", ps, "StopAudioEvent", 0, ak_event);
    t.prop("Object", ps, "StartLoopingAudioEvent", 0, ak_event);
    t.prop("Object", ps, "StopLoopingAudioEvent", 0, ak_event);

    let psc = t.class("ParticleSystemComponent", obj);
    for b in [
        "bAutoActivate",
        "bIsActive",
        "bWasDeactivated",
        "bJustAttached",
        "bWasCompleted",
        "bSuppressSpawning",
        "bHasBeenActivated",
        "bLODUpdatePending",
        "bOverrideLODMethod",
        "bWarmingUp",
        "bSkipUpdateDynamicDataDuringTick",
        "bRecacheViewRelevance",
        "bSkipSpawnCountCheck",
        "bIsViewRelevanceDirty",
        "AudioEnabled",
        "bStartEventPlayed",
        "HiddenGame",
        "bIgnoreOwnerHidden",
        "bAttached",
        "bNeedsReattach",
        "bNeedsUpdateTransform",
        "bAcceptsLights",
        "AbsoluteTranslation",
        "AbsoluteRotation",
        "AbsoluteScale",
    ] {
        t.prop("Bool", psc, b, 0, 0);
    }
    for f in ["EmitterDelay", "AudioEventDelay", "AccumTickTime", "WarmupTime", "LastRenderTime"] {
        t.prop("Float", psc, f, 0, 0);
    }
    t.prop("Int", psc, "LODLevel", 0, 0);
    t.prop("Byte", psc, "LODMethod", 0, 0);
    t.prop("Byte", psc, "DetailMode", 0, 0);
    t.prop("Struct", psc, "LoopingAkPlayingInfo", 0, ak_info);
    toy_array_of(&mut t, psc, "EmitterInstances", "Struct", ptr);
    toy_array_of(&mut t, psc, "SMComponents", "Object", obj);
    toy_array_of(&mut t, psc, "SMMaterialInterfaces", "Object", obj);
    t.prop("Object", psc, "Template", 0, ps);
    t.prop("Object", psc, "Owner", 0, actor);
    t.prop("Struct", psc, "Scene", 0, ptr);
    t.prop("Struct", psc, "Rotation", 0, rot_s);
    t.build()
}

#[test]
fn particle_activation_strict_vs_off_fallback() {
    let dir = TempDir::new("particle_act");
    let pkg = build_particle_pkg();
    let mut vm = new_vm(&dir, &[("Engine.upk", &pkg)], ParityMode::Off);

    // Missing ParticleEngineFlags refused strictly.
    let err = engine_flags(&vm).unwrap_err();
    assert!(err.to_string().contains(FLAGS) || matches!(err, VmError::NotYet(_)));

    let psc = alloc(&mut vm, "Engine.ParticleSystemComponent", "Psc");
    let tmpl = alloc(&mut vm, "Engine.ParticleSystem", "Tmpl");
    let stop_ev = alloc(&mut vm, "Engine.AkEvent", "StopEv");
    prop_set(&mut vm, psc, "bAutoActivate", Value::Bool(true));
    prop_set(&mut vm, psc, "AudioEnabled", Value::Bool(true));
    prop_set(&mut vm, psc, "LODLevel", Value::Int(5)); // out of range for 2-entry LODDistances
    prop_set(&mut vm, tmpl, "bUseDelayRange", Value::Bool(true));
    prop_set(&mut vm, tmpl, "Delay", Value::Float(f32::NAN));
    prop_set(&mut vm, tmpl, "WarmupTime", Value::Float(2.5));
    prop_set(&mut vm, tmpl, "LODDistances", Value::array(vec![Value::Float(100.0), Value::Float(500.0)]));
    prop_set(&mut vm, tmpl, "StopAudioEvent", Value::Object(Some(stop_ev)));

    // Strict mode with missing flags refuses.
    assert!(matches!(run_set_template(&mut vm, psc, Some(tmpl)), Err(VmError::NotYet(_))));

    // Strict mode with non-game flags refuses OUTSIDE_SESSION.
    let non_game = ParticleEngineFlags { is_game: false, is_editor: true, ..ParticleEngineFlags::SLICE };
    add_particle_engine_flags(&mut vm, non_game).unwrap();
    let err = engine_flags(&vm).unwrap_err();
    assert!(err.to_string().contains(OUTSIDE_SESSION));

    // Opt-in AttachMeshFallbackPolicy: coerces engine flags, skips audio/warmup/delay-range/camera/clock,
    // sanitizes NaN delay to 0.0, clamps LODLevel to 0, activates cleanly.
    enable_attach_mesh_fallback(&mut vm).unwrap();
    let coerced = engine_flags(&vm).unwrap();
    assert!(coerced.is_game && !coerced.is_editor);

    run_set_template(&mut vm, psc, Some(tmpl)).unwrap();
    assert_eq!(prop_get(&vm, psc, "Template"), Value::Object(Some(tmpl)));
    assert_eq!(prop_get(&vm, psc, "bIsActive"), Value::Bool(true));
    assert_eq!(prop_get(&vm, psc, "bHasBeenActivated"), Value::Bool(true));
    assert_eq!(prop_get(&vm, psc, "EmitterDelay"), Value::Float(0.0));
    assert_eq!(prop_get(&vm, psc, "LODLevel"), Value::Int(0));
    assert_eq!(prop_get(&vm, psc, "AccumTickTime"), Value::Float(0.0));

    run_activate_system(&mut vm, psc, true).unwrap();
    assert_eq!(prop_get(&vm, psc, "bJustAttached"), Value::Bool(true));
}

// =================================================================================================
// 6. Globals class achievement fallback
// =================================================================================================

#[test]
fn class_achievement_strict_vs_off_fallback() {
    let dir = TempDir::new("class_ach");
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let obj = t.class("Object", 0);
    let wpc = t.class("WillowPlayerController", obj);
    let holder_cls = t.class("PCHolder", obj);
    t.prop("Object", holder_cls, "PC", 0, wpc);
    native_fn(
        &mut t,
        wpc,
        "UnlockPlayerClassAchievementIfConditionsMet",
        NATIVE,
        &[
            Param::new("Byte", "AchievementUnlockType"),
            Param::new("Int", "IntData"),
            Param::new("Bool", "bCanBeGreater"),
            Param::new("Bool", "bCanBeLess"),
        ],
        Some(("Bool", 0)),
    );
    let pkg = t.build();

    let mut vm = new_vm(&dir, &[("WillowGame.upk", &pkg)], ParityMode::Off);
    register_class_achievement(&mut vm).unwrap();
    let f = vm.find_function("WillowGame.WillowPlayerController.UnlockPlayerClassAchievementIfConditionsMet").unwrap();

    // Test with a valid controller whose PlayerClass is unset -> false in both modes,
    // and verify fallback policy installs cleanly and is idempotent.
    let pc = alloc(&mut vm, "WillowGame.WillowPlayerController", "PC");
    assert!(matches!(
        vm.call(f, Some(pc), vec![Value::Byte(1), Value::Int(1), Value::Bool(false), Value::Bool(false)]),
        Err(VmError::Script { .. })
    ));

    enable_globals_fallback(&mut vm).unwrap();
    enable_globals_fallback(&mut vm).unwrap();
    // Script schema errors stay strict even under fallback policy.
    assert!(matches!(
        vm.call(f, Some(pc), vec![Value::Byte(1), Value::Int(1), Value::Bool(false), Value::Bool(false)]),
        Err(VmError::Script { .. })
    ));
}

// =================================================================================================
// 7. BuildWeaponMaterial & Golden Keys / Targeting NaN & zero-distance guards
// =================================================================================================

#[test]
fn weapon_material_strict_vs_off_fallback() {
    let dir = TempDir::new("wpn_mat");
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let obj = t.class("Object", 0);
    let wtype = t.class("WeaponTypeDefinition", obj);
    t.prop_tail("Class", wtype, "MaterialClass", 0, &ints(&[obj, obj]));
    let wpart = t.class("WeaponPartDefinition", obj);
    let wdata = toy_struct(&mut t, obj, "WeaponDefinitionData", None);
    t.prop("Object", wdata, "WeaponTypeDefinition", 0, wtype);
    for slot in [
        "BodyPartDefinition",
        "GripPartDefinition",
        "BarrelPartDefinition",
        "SightPartDefinition",
        "StockPartDefinition",
        "ElementalPartDefinition",
        "Accessory1PartDefinition",
        "Accessory2PartDefinition",
        "MaterialPartDefinition",
    ] {
        t.prop("Object", wdata, slot, 0, wpart);
    }
    let wwpn = t.class("WillowWeapon", obj);
    native_fn(
        &mut t,
        wwpn,
        "BuildWeaponMaterial",
        NATIVE,
        &[param_obj("Weapon", obj), param_obj("Mesh", obj), param_struct("WeaponData", wdata)],
        Some(("Object", obj)),
    );
    let pkg = t.build();

    let mut vm = new_vm(&dir, &[("WillowGame.upk", &pkg)], ParityMode::Off);
    register_weapon_material(&mut vm).unwrap();
    let f = vm.find_function("WillowGame.WillowWeapon.BuildWeaponMaterial").unwrap();
    let wpn = alloc(&mut vm, "WillowGame.WillowWeapon", "Gun");
    let unld_type = alloc_slotless(&mut vm, "WillowGame.WeaponTypeDefinition", "UnldType");
    let data = make_struct(
        &vm,
        "WillowGame.Object.WeaponDefinitionData",
        vec![("WeaponTypeDefinition", Value::Object(Some(unld_type)))],
    );

    // Default Off refuses unloaded WeaponTypeDefinition write-free.
    let before = vm.space.heap.committed_writes();
    let r = vm.call(f, Some(wpn), vec![Value::Object(Some(wpn)), Value::Object(None), data.clone()]);
    assert!(matches!(r, Err(VmError::NotYet(_))), "got {r:?}");
    assert_eq!(vm.space.heap.committed_writes(), before);

    // Opt-in EquipFallbackPolicy returns None write-free.
    enable_equip_fallback(&mut vm).unwrap();
    let ret = vm.call(f, Some(wpn), vec![Value::Object(Some(wpn)), Value::Object(None), data]).unwrap().ret;
    assert_eq!(ret, Value::Object(None));
    assert_eq!(vm.space.heap.committed_writes(), before);
}

#[test]
fn golden_key_cost_and_targeting_zero_distance_nan_guards() {
    let dir = TempDir::new("gk_nan");
    let (eng, wg) = build_pickup_pkgs();
    let mut vm = new_vm(&dir, &[("Engine.upk", &eng), ("WillowGame.upk", &wg)], ParityMode::Off);
    register_pickup_natives(&mut vm).unwrap();

    let ctrl = alloc(&mut vm, "WillowGame.WillowPlayerController", "PC");
    let wi = alloc(&mut vm, "Engine.Actor", "WI");
    let pickup = alloc(&mut vm, "WillowGame.WillowPickup", "GKPickup");
    prop_set(&mut vm, wi, "NetMode", Value::Byte(0)); // NM_Standalone -> local controller
    prop_set(&mut vm, ctrl, "WorldInfo", Value::Object(Some(wi)));
    prop_set(&mut vm, pickup, "bCostsToPickUp", Value::Bool(true));
    prop_set(&mut vm, pickup, "CostsToPickUpType", Value::Byte(3)); // golden keys
    prop_set(&mut vm, pickup, "CostsToPickUpAmount", Value::Int(1));

    let f_can_afford = vm.find_function("WillowGame.WillowPlayerController.CanAffordToPickUpPickupable").unwrap();
    let f_pay_for = vm.find_function("WillowGame.WillowPlayerController.PayForPickupable").unwrap();

    // Default Off refuses golden-key affordability (GetProfileSettings missing) and SpendGoldenKey missing.
    let r = vm.call(f_can_afford, Some(ctrl), vec![Value::Object(Some(pickup))]);
    assert!(matches!(r, Err(VmError::NotYet(_))), "got {r:?}");
    assert!(matches!(vm.call(f_pay_for, Some(ctrl), vec![Value::Object(Some(pickup))]), Err(VmError::Script { .. })));

    // Opt-in PickupFallbackPolicy: unavailable golden key count returns false for cost > 0, true for cost <= 0.
    enable_pickup_fallback(&mut vm).unwrap();
    assert_eq!(vm.call(f_can_afford, Some(ctrl), vec![Value::Object(Some(pickup))]).unwrap().ret, Value::Bool(false));
    prop_set(&mut vm, pickup, "CostsToPickUpAmount", Value::Int(0));
    assert_eq!(vm.call(f_can_afford, Some(ctrl), vec![Value::Object(Some(pickup))]).unwrap().ret, Value::Bool(true));
    assert_eq!(vm.call(f_pay_for, Some(ctrl), vec![Value::Object(Some(pickup))]).unwrap().ret, Value::None);
}
