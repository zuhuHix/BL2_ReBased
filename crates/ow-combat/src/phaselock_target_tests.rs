//! Clean-room synthetic tests for `Pawn.IsAliveAndWell` and the five `ITargetable` Phaselock targeting queries
//! (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` sections 3, 5.2, 6.4, 6.5 and hub ruling 2 of `2026-12-04-17`).
//! AGENTS.md rule 9: invented classes and values. AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    vec_ty: StructId,
    rot_ty: StructId,
    bounds_ty: StructId,
    cloak_none: u8,
    cloak_hide: u8,
    cloak_visible_hud: u8,
    injured_none: u8,
    injured_start: u8,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: obj };

    let cloak_entries = [
        vm.space.names.intern("CLOAKSTYLE_None"),
        vm.space.names.intern("CLOAKSTYLE_Hide"),
        vm.space.names.intern("CLOAKSTYLE_VisibleHUD"),
    ];
    let cloak_enum = vm
        .space
        .classes
        .define_enum("WillowGame.BodyClassDefinition.ECloakStyle", cloak_entries.to_vec())
        .unwrap();
    let injured_entries = [
        vm.space.names.intern("INJUREDDEAD_None"),
        vm.space.names.intern("INJUREDDEAD_Start"),
    ];
    let injured_enum = vm
        .space
        .classes
        .define_enum("WillowGame.WillowPawn.EInjuredDeadState", injured_entries.to_vec())
        .unwrap();

    let vec_props = ["X", "Y", "Z"].map(|n| decl(&mut vm, n, PropKind::Float)).to_vec();
    let vec_ty = vm.space.classes.define_struct("Core.Object.Vector", None, vec_props).unwrap();
    let rot_props = ["Pitch", "Yaw", "Roll"].map(|n| decl(&mut vm, n, PropKind::Int)).to_vec();
    let rot_ty = vm.space.classes.define_struct("Core.Object.Rotator", None, rot_props).unwrap();
    let bounds_props = vec![
        decl(&mut vm, "Origin", PropKind::Struct(vec_ty)),
        decl(&mut vm, "BoxExtent", PropKind::Struct(vec_ty)),
        decl(&mut vm, "SphereRadius", PropKind::Float),
    ];
    let bounds_ty = vm
        .space
        .classes
        .define_struct("Core.Object.BoxSphereBounds", None, bounds_props)
        .unwrap();

    let mesh_props = vec![
        decl(&mut vm, "Bounds", PropKind::Struct(bounds_ty)),
        decl(&mut vm, "bAttached", PropKind::Bool),
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "SkeletalMesh", o.clone()),
    ];
    vm.space
        .classes
        .define("Engine.SkeletalMeshComponent", Some(obj), mesh_props)
        .unwrap();
    vm.space.classes.define("Engine.SkeletalMesh", Some(obj), vec![]).unwrap();

    let bc_props = vec![
        decl(&mut vm, "bCloakUseParentData", PropKind::Bool),
        decl(&mut vm, "AnimationParentBody", o.clone()),
        decl(&mut vm, "CloakStyle", PropKind::Byte { enum_: Some(cloak_enum) }),
    ];
    vm.space
        .classes
        .define("WillowGame.BodyClassDefinition", Some(obj), bc_props)
        .unwrap();

    let actor_props = vec![
        decl(&mut vm, "bDeleteMe", PropKind::Bool),
        decl(&mut vm, "bHidden", PropKind::Bool),
        decl(&mut vm, "Location", PropKind::Struct(vec_ty)),
        decl(&mut vm, "Rotation", PropKind::Struct(rot_ty)),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(obj), actor_props).unwrap();

    let pawn_props = vec![
        decl(&mut vm, "bIsInjured", PropKind::Bool),
        decl(&mut vm, "bIsDead", PropKind::Bool),
        decl(&mut vm, "bAutoAimTarget", PropKind::Bool),
        decl(&mut vm, "DrivenVehicle", o.clone()),
        decl(&mut vm, "Mesh", o.clone()),
        decl(&mut vm, "BaseEyeHeight", PropKind::Float),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let driver_decl = decl(&mut vm, "Driver", o.clone());
    let vehicle = vm
        .space
        .classes
        .define("Engine.Vehicle", Some(pawn), vec![driver_decl])
        .unwrap();
    let svehicle = vm.space.classes.define("Engine.SVehicle", Some(vehicle), vec![]).unwrap();
    let seat_def_props = vec![
        decl(&mut vm, "IsAttachedRiderSeat", PropKind::Bool),
        decl(&mut vm, "DisplayHealthBarForPassenger", PropKind::Bool),
    ];
    vm.space
        .classes
        .define("WillowGame.WillowVehicleSeatDefinition", Some(obj), seat_def_props)
        .unwrap();
    let seat_def_field = decl(&mut vm, "SeatDefinition", o.clone());
    let def_seat_ty = vm
        .space
        .classes
        .define_struct("WillowGame.VehicleClassDefinition.SeatDefEntry", None, vec![seat_def_field])
        .unwrap();
    let vdef_props = vec![
        decl(&mut vm, "Seats", PropKind::Array(Box::new(PropKind::Struct(def_seat_ty)))),
        decl(&mut vm, "TargetableSocket", PropKind::Name),
    ];
    vm.space
        .classes
        .define("WillowGame.VehicleClassDefinition", Some(obj), vdef_props)
        .unwrap();
    let seat_pawn_field = decl(&mut vm, "SeatPawn", o.clone());
    let seat_ty = vm
        .space
        .classes
        .define_struct("WillowGame.WillowVehicle.SeatEntry", None, vec![seat_pawn_field])
        .unwrap();
    let wvb = vm.space.classes.define("WillowGame.WillowVehicleBase", Some(svehicle), vec![]).unwrap();
    let wveh_props = vec![
        decl(&mut vm, "VehicleDef", o.clone()),
        decl(&mut vm, "Seats", PropKind::Array(Box::new(PropKind::Struct(seat_ty)))),
    ];
    let wveh = vm.space.classes.define("WillowGame.WillowVehicle", Some(wvb), wveh_props).unwrap();
    vm.space.classes.define("WillowGame.WillowVehicle_WheeledVehicle", Some(wveh), vec![]).unwrap();
    let wwp_props = vec![
        decl(&mut vm, "SeatIndexReceived", PropKind::Bool),
        decl(&mut vm, "MyVehicle", o.clone()),
        decl(&mut vm, "MySeatIndex", PropKind::Int),
    ];
    vm.space.classes.define("WillowGame.WillowWeaponPawn", Some(wvb), wwp_props).unwrap();

    let proj_props = vec![
        decl(&mut vm, "bAutoAimTarget", PropKind::Bool),
        decl(&mut vm, "MyMeshClone", o.clone()),
    ];
    let proj = vm.space.classes.define("WillowGame.WillowProjectile", Some(actor), proj_props).unwrap();
    vm.space.classes.define("WillowGame.WillowServerSideProjectile", Some(proj), vec![]).unwrap();

    let io_def_props = vec![
        decl(&mut vm, "TargetableSocket", PropKind::Name),
        decl(&mut vm, "TargetableOffset", PropKind::Struct(vec_ty)),
    ];
    vm.space
        .classes
        .define("WillowGame.InteractiveObjectDefinition", Some(obj), io_def_props)
        .unwrap();
    let io_props = vec![
        decl(&mut vm, "InteractiveObjectDefinition", o.clone()),
        decl(&mut vm, "ObjectMesh", o.clone()),
    ];
    let io_cls = vm
        .space
        .classes
        .define("WillowGame.WillowInteractiveObject", Some(actor), io_props)
        .unwrap();
    vm.space.classes.define("Test.SubInteractiveObject", Some(io_cls), vec![]).unwrap();
    let gpawn = vm.space.classes.define("GearboxFramework.GearboxPawn", Some(pawn), vec![]).unwrap();
    let wp_props = vec![
        decl(&mut vm, "BodyClass", o.clone()),
        decl(&mut vm, "bCloaked", PropKind::Byte { enum_: None }),
        decl(&mut vm, "InjuredDeadState", PropKind::Byte { enum_: Some(injured_enum) }),
    ];
    let wpawn = vm.space.classes.define("WillowGame.WillowPawn", Some(gpawn), wp_props).unwrap();
    let _wplayer = vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(wpawn), vec![]).unwrap();
    let ai_props = vec![
        decl(&mut vm, "bOverrideAutoAimOrigin", PropKind::Bool),
        decl(&mut vm, "AutoAimOriginOverride", PropKind::Struct(vec_ty)),
        decl(&mut vm, "bOverrideAutoAimRange", PropKind::Bool),
        decl(&mut vm, "AutoAimRangeOverride", PropKind::Float),
    ];
    let wai = vm.space.classes.define("WillowGame.WillowAIPawn", Some(wpawn), ai_props).unwrap();

    // Malformed subclass with array_dim = 2 on bDeleteMe to check strict scalar validation.
    let mut bad_del = decl(&mut vm, "bDeleteMe", PropKind::Bool);
    bad_del.array_dim = 2;
    vm.space.classes.define("Test.ArrayDeletePawn", Some(pawn), vec![bad_del]).unwrap();

    // Declare IsAliveAndWell ONLY on `Engine.Pawn` (matching cooked packages, review r1 of #842, finding 2) so
    // subclass calls exercise inherited VM method dispatch rather than separate subclass native declarations!
    let f = FunctionDecl::native(ObjectPath::parse(BASE_IS_ALIVE_AND_WELL_KEY).unwrap(), BASE_IS_ALIVE_AND_WELL_KEY)
        .with_owner(pawn)
        .with_result(decl(&mut vm, "ReturnValue", PropKind::Bool));
    let alive_id = vm.declare_function(f).unwrap();
    vm.declare_method(pawn, "IsAliveAndWell", None, alive_id).unwrap();
    // Script-only subclass of WillowAIPawn to verify inherited dispatch reaches it too.
    vm.space.classes.define("Test.CustomAIPawn", Some(wai), vec![]).unwrap();

    Fx {
        vm,
        vec_ty,
        rot_ty,
        bounds_ty,
        cloak_none: 0,
        cloak_hide: 1,
        cloak_visible_hud: 2,
        injured_none: 0,
        injured_start: 1,
    }
}

impl Fx {
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }
    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
    fn vec(&self, x: f32, y: f32, z: f32) -> Value {
        Value::structure(self.vec_ty, vec![Value::Float(x), Value::Float(y), Value::Float(z)])
    }
    fn rot(&self, p: i32, y: i32, r: i32) -> Value {
        Value::structure(self.rot_ty, vec![Value::Int(p), Value::Int(y), Value::Int(r)])
    }
    fn bounds(&self, origin: [f32; 3], radius: f32) -> Value {
        Value::structure(
            self.bounds_ty,
            vec![self.vec(origin[0], origin[1], origin[2]), self.vec(0.0, 0.0, 0.0), Value::Float(radius)],
        )
    }
    fn marks(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), self.vm.rng.draws(), self.vm.defs.load_transitions())
    }
}

fn not_ported<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "expected NotPorted, got {n:?}");
            n.what.to_string()
        }
        other => panic!("expected NotYet(NotPorted), got {other:?}"),
    }
}

#[test]
fn is_alive_and_well_matches_three_flags_across_all_five_pawn_classes() {
    let mut x = fx_in(ParityMode::Off);
    register(&mut x.vm).unwrap();
    // Review r1 of #842 (finding 2): inherited VM dispatch through `Engine.Pawn.IsAliveAndWell` on every subclass!
    for path in [
        "Engine.Pawn",
        "GearboxFramework.GearboxPawn",
        "WillowGame.WillowPawn",
        "WillowGame.WillowPlayerPawn",
        "WillowGame.WillowAIPawn",
        "Test.CustomAIPawn",
    ] {
        let cls = x.vm.space.classes.by_path(path).unwrap();
        let method = x.vm.find_method(cls, "IsAliveAndWell", None).unwrap().expect("inherited method");
        let p = x.make(path);
        let before = x.marks();
        assert_eq!(x.vm.call(method, Some(p), vec![]).unwrap().ret, Value::Bool(true), "{path} healthy via VM dispatch");
        assert_eq!(x.marks(), before);

        for flag in ["bDeleteMe", "bIsInjured", "bIsDead"] {
            x.set(p, flag, Value::Bool(true));
            assert_eq!(x.vm.call(method, Some(p), vec![]).unwrap().ret, Value::Bool(false), "{path} with {flag}=true");
            x.set(p, flag, Value::Bool(false));
        }
    }

    // Non-pawn -> NotPorted; cold pawn -> NotPorted (never loads); array_dim != 1 -> VmError::Script.
    let pawn_method = x.vm.find_function(BASE_IS_ALIVE_AND_WELL_KEY).unwrap();
    let actor = x.make("Engine.Actor");
    assert_eq!(not_ported(x.vm.call(pawn_method, Some(actor), vec![])), UNSUPPORTED_ALIVE_CLASS);
    let cold = x.lazy("WillowGame.WillowAIPawn");
    let before_cold = x.marks();
    not_ported(x.vm.call(pawn_method, Some(cold), vec![]));
    assert_eq!(x.marks(), before_cold, "cold receiver stays unloaded");
    let bad_arr = x.make("Test.ArrayDeletePawn");
    assert!(matches!(x.vm.call(pawn_method, Some(bad_arr), vec![]), Err(VmError::Script { .. })));

    // Reference binds nothing.
    let mut rfx = fx_in(ParityMode::Reference);
    register(&mut rfx.vm).unwrap();
    let f = rfx.vm.find_function(BASE_IS_ALIVE_AND_WELL_KEY).unwrap();
    assert!(!rfx.vm.is_bound_unaudited(f), "{BASE_IS_ALIVE_AND_WELL_KEY} must stay unbound in Reference");
}

#[test]
fn is_auto_aim_target_checks_hidden_and_flag_before_driven_vehicle_virtuals() {
    let mut x = fx_in(ParityMode::Off);
    let ai = x.make("WillowGame.WillowAIPawn");
    let player = x.make("WillowGame.WillowPlayerPawn");
    let plain_veh = x.make("Engine.Vehicle");
    let wveh = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    let turret = x.make("WillowGame.WillowWeaponPawn");
    let vdef = x.make("WillowGame.VehicleClassDefinition");
    let seat0_def = x.make("WillowGame.WillowVehicleSeatDefinition");
    let seat1_def = x.make("WillowGame.WillowVehicleSeatDefinition");
    let def_seat_ty = x.vm.space.classes.struct_by_path("WillowGame.VehicleClassDefinition.SeatDefEntry").unwrap();
    let seat_ty = x.vm.space.classes.struct_by_path("WillowGame.WillowVehicle.SeatEntry").unwrap();

    // Wire up VehicleDef.Seats[0] = seat0_def, Seats[1] = seat1_def; wveh.Seats[0].SeatPawn = wveh, [1] = turret.
    x.set(
        vdef,
        "Seats",
        Value::array(vec![
            Value::structure(def_seat_ty, vec![Value::Object(Some(seat0_def))]),
            Value::structure(def_seat_ty, vec![Value::Object(Some(seat1_def))]),
        ]),
    );
    x.set(wveh, "VehicleDef", Value::Object(Some(vdef)));
    x.set(
        wveh,
        "Seats",
        Value::array(vec![
            Value::structure(seat_ty, vec![Value::Object(Some(wveh))]),
            Value::structure(seat_ty, vec![Value::Object(Some(turret))]),
        ]),
    );
    x.set(turret, "MyVehicle", Value::Object(Some(wveh)));
    x.set(turret, "MySeatIndex", Value::Int(1));

    // bAutoAimTarget false -> false.
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap());
    assert!(!is_auto_aim_target(&x.vm, player).unwrap());

    // bAutoAimTarget true, bHidden true: AI rejects, WillowPlayerPawn still returns true!
    x.set(ai, "bAutoAimTarget", Value::Bool(true));
    x.set(ai, "bHidden", Value::Bool(true));
    x.set(player, "bAutoAimTarget", Value::Bool(true));
    x.set(player, "bHidden", Value::Bool(true));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap());
    assert!(is_auto_aim_target(&x.vm, player).unwrap());

    // NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md §2.3: bHidden (on AI) and !bAutoAimTarget (all pawns)
    // short-circuit to false BEFORE reading DrivenVehicle (even if DrivenVehicle is an unloaded stand-in!).
    let cold_veh = x.lazy("WillowGame.WillowVehicle");
    x.set(ai, "DrivenVehicle", Value::Object(Some(cold_veh)));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap(), "hidden AI short-circuits before DrivenVehicle");
    x.set(ai, "bHidden", Value::Bool(false));
    x.set(ai, "bAutoAimTarget", Value::Bool(false));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap(), "!bAutoAimTarget AI short-circuits before DrivenVehicle");
    x.set(player, "bAutoAimTarget", Value::Bool(false));
    x.set(player, "DrivenVehicle", Value::Object(Some(cold_veh)));
    assert!(!is_auto_aim_target(&x.vm, player).unwrap(), "!bAutoAimTarget player short-circuits before DrivenVehicle");

    // When flags pass and DrivenVehicle is cold -> NotPorted!
    x.set(player, "bAutoAimTarget", Value::Bool(true));
    not_ported(is_auto_aim_target(&x.vm, player));

    // Virtual A (non-AI pawn): Vehicle / SVehicle / WillowVehicleBase / WillowVehicle -> constant false;
    // WillowWeaponPawn -> SeatIndexReceived && IsAttachedRiderSeat!
    x.set(player, "DrivenVehicle", Value::Object(Some(plain_veh)));
    assert!(!is_auto_aim_target(&x.vm, player).unwrap());
    x.set(player, "DrivenVehicle", Value::Object(Some(wveh)));
    assert!(!is_auto_aim_target(&x.vm, player).unwrap());
    x.set(player, "DrivenVehicle", Value::Object(Some(turret)));
    assert!(!is_auto_aim_target(&x.vm, player).unwrap(), "SeatIndexReceived=false -> false");
    x.set(turret, "SeatIndexReceived", Value::Bool(true));
    assert!(!is_auto_aim_target(&x.vm, player).unwrap(), "IsAttachedRiderSeat=false -> false");
    x.set(seat1_def, "IsAttachedRiderSeat", Value::Bool(true));
    assert!(is_auto_aim_target(&x.vm, player).unwrap(), "IsAttachedRiderSeat=true -> true");
    x.set(turret, "MySeatIndex", Value::Int(-1));
    assert!(!is_auto_aim_target(&x.vm, player).unwrap(), "negative MySeatIndex -> false");
    x.set(turret, "MySeatIndex", Value::Int(1));

    // Virtual B (AI pawn): Vehicle/SVehicle/WillowVehicleBase -> false; WillowVehicle -> Driver && Seats[0].DisplayHealthBarForPassenger;
    // WillowWeaponPawn -> Driver && matching seat i DisplayHealthBarForPassenger!
    x.set(ai, "bAutoAimTarget", Value::Bool(true));
    x.set(ai, "DrivenVehicle", Value::Object(Some(plain_veh)));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap());
    x.set(ai, "DrivenVehicle", Value::Object(Some(wveh)));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap(), "Driver=None -> false");
    x.set(wveh, "Driver", Value::Object(Some(ai)));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap(), "seat0 DisplayHealthBarForPassenger=false -> false");
    x.set(seat0_def, "DisplayHealthBarForPassenger", Value::Bool(true));
    assert!(is_auto_aim_target(&x.vm, ai).unwrap(), "seat0 DisplayHealthBarForPassenger=true -> true");
    x.set(ai, "DrivenVehicle", Value::Object(Some(turret)));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap(), "turret Driver=None -> false");
    x.set(turret, "Driver", Value::Object(Some(ai)));
    assert!(!is_auto_aim_target(&x.vm, ai).unwrap(), "seat1 DisplayHealthBarForPassenger=false -> false");
    x.set(seat1_def, "DisplayHealthBarForPassenger", Value::Bool(true));
    assert!(is_auto_aim_target(&x.vm, ai).unwrap(), "seat1 DisplayHealthBarForPassenger=true -> true");

    // Engine-native stand-in DrivenVehicle refuses NotPorted.
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let native_veh_cls = x.vm.space.classes.define("Test.NativeVehicleStandIn", Some(obj_cls), vec![]).unwrap();
    x.vm.space.classes.mark_native(native_veh_cls).unwrap();
    let native_veh = x.vm.space.alloc(native_veh_cls, "NatVeh", None, Origin::Runtime).unwrap();
    x.set(ai, "DrivenVehicle", Value::Object(Some(native_veh)));
    assert_eq!(not_ported(is_auto_aim_target(&x.vm, ai)), DRIVEN_VEHICLE_AUTO_AIM);

    // Clear DrivenVehicle -> normal true behavior.
    x.set(ai, "DrivenVehicle", Value::Object(None));
    assert!(is_auto_aim_target(&x.vm, ai).unwrap());
}

#[test]
fn is_targetable_checks_ai_cloak_parent_walk_and_injured_fallback() {
    let mut x = fx_in(ParityMode::Off);
    let ai = x.make("WillowGame.WillowAIPawn");
    let player = x.make("WillowGame.WillowPlayerPawn");
    let gpawn = x.make("GearboxFramework.GearboxPawn");
    let child_bc = x.make("WillowGame.BodyClassDefinition");
    let parent_bc = x.make("WillowGame.BodyClassDefinition");

    // AI cloaked with parent walk (child bCloakUseParentData = true -> parent CloakStyle = CLOAKSTYLE_Hide).
    x.set(ai, "BodyClass", Value::Object(Some(child_bc)));
    x.set(ai, "bCloaked", Value::Byte(1));
    x.set(child_bc, "bCloakUseParentData", Value::Bool(true));
    x.set(child_bc, "AnimationParentBody", Value::Object(Some(parent_bc)));
    x.set(child_bc, "CloakStyle", Value::Byte(x.cloak_visible_hud));
    x.set(parent_bc, "CloakStyle", Value::Byte(x.cloak_hide));

    let before = x.marks();
    assert!(!is_targetable(&x.vm, ai, false).unwrap(), "cloaked Hide with ignore_cloak=false -> false");
    assert!(is_targetable(&x.vm, ai, true).unwrap(), "ignore_cloak=true bypasses cloak");
    assert_eq!(x.marks(), before);

    // Parent CloakStyle = CLOAKSTYLE_VisibleHUD -> targetable even when ignore_cloak=false.
    x.set(parent_bc, "CloakStyle", Value::Byte(x.cloak_visible_hud));
    assert!(is_targetable(&x.vm, ai, false).unwrap());

    // CloakStyle = CLOAKSTYLE_None while bCloaked != 0 -> != VisibleHUD -> false.
    x.set(parent_bc, "CloakStyle", Value::Byte(x.cloak_none));
    assert!(!is_targetable(&x.vm, ai, false).unwrap());

    // Cycle in AnimationParentBody while bCloakUseParentData is set -> NotPorted.
    x.set(parent_bc, "bCloakUseParentData", Value::Bool(true));
    x.set(parent_bc, "AnimationParentBody", Value::Object(Some(child_bc)));
    assert_eq!(not_ported(is_targetable(&x.vm, ai, false)), CLOAK_PARENT_CYCLE);

    // AI has NO injured fallback when bIsDead = true (even if bIsInjured = true).
    x.set(ai, "bCloaked", Value::Byte(0));
    x.set(ai, "bIsDead", Value::Bool(true));
    x.set(ai, "bIsInjured", Value::Bool(true));
    assert!(!is_targetable(&x.vm, ai, false).unwrap());

    // WillowPlayerPawn dead + injured: true iff InjuredDeadState == INJUREDDEAD_None.
    x.set(player, "bIsDead", Value::Bool(true));
    x.set(player, "bIsInjured", Value::Bool(true));
    x.set(player, "InjuredDeadState", Value::Byte(x.injured_none));
    assert!(is_targetable(&x.vm, player, false).unwrap());
    x.set(player, "InjuredDeadState", Value::Byte(x.injured_start));
    assert!(!is_targetable(&x.vm, player, false).unwrap());

    // GearboxPawn dead + injured: unconditional true.
    x.set(gpawn, "bIsDead", Value::Bool(true));
    x.set(gpawn, "bIsInjured", Value::Bool(true));
    assert!(is_targetable(&x.vm, gpawn, false).unwrap());

    // Review r1 of #842 (finding 5): guarded cloak skips + missing cloak field -> NotRead (per #839 §5.2).
    let mut vm2 = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let obj2 = vm2.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o2 = PropKind::Object { class: obj2 };
    let cloak_entries2 = [
        vm2.space.names.intern("CLOAKSTYLE_None"),
        vm2.space.names.intern("CLOAKSTYLE_Hide"),
        vm2.space.names.intern("CLOAKSTYLE_VisibleHUD"),
    ];
    let cloak_enum2 = vm2
        .space
        .classes
        .define_enum("WillowGame.BodyClassDefinition.ECloakStyle", cloak_entries2.to_vec())
        .unwrap();
    let p_del = vec![decl(&mut vm2, "bDeleteMe", PropKind::Bool)];
    let act2 = vm2.space.classes.define("Engine.Actor", Some(obj2), p_del).unwrap();
    let p_dead = vec![decl(&mut vm2, "bIsDead", PropKind::Bool)];
    let pawn2 = vm2.space.classes.define("Engine.Pawn", Some(act2), p_dead).unwrap();
    // Minimal WillowAIPawn missing bCloaked and BodyClass:
    let ai_min_cls = vm2.space.classes.define("WillowGame.WillowAIPawn", Some(pawn2), vec![]).unwrap();
    let ai_min = vm2.space.alloc(ai_min_cls, "MinAI", None, Origin::Runtime).unwrap();
    // With ignore_cloak=true, skips bCloaked/BodyClass and returns true!
    assert!(is_targetable(&vm2, ai_min, true).unwrap());
    // With ignore_cloak=false, missing bCloaked returns NotPorted (NOT Script)!
    assert_eq!(not_ported(is_targetable(&vm2, ai_min, false)), CLOAK_MISSING_FIELD);

    // BodyClass without AnimationParentBody: bCloakUseParentData=false skips AnimationParentBody and succeeds;
    // bCloakUseParentData=true refuses NotRead on missing AnimationParentBody; missing CloakStyle refuses NotRead.
    let p_ai_full = vec![
        decl(&mut vm2, "bCloaked", PropKind::Byte { enum_: None }),
        decl(&mut vm2, "BodyClass", o2),
    ];
    let ai_full_cls = vm2.space.classes.define("Test.CloakedAI", Some(ai_min_cls), p_ai_full).unwrap();
    let p_bc_np = vec![
        decl(&mut vm2, "bCloakUseParentData", PropKind::Bool),
        decl(&mut vm2, "CloakStyle", PropKind::Byte { enum_: Some(cloak_enum2) }),
    ];
    let bc_no_parent_cls = vm2.space.classes.define("Test.BodyNoParent", Some(obj2), p_bc_np).unwrap();
    let p_bc_ns = vec![decl(&mut vm2, "bCloakUseParentData", PropKind::Bool)];
    let bc_no_style_cls = vm2.space.classes.define("Test.BodyNoStyle", Some(obj2), p_bc_ns).unwrap();
    let ai_c = vm2.space.alloc(ai_full_cls, "CloakedAI", None, Origin::Runtime).unwrap();
    let bc_np = vm2.space.alloc(bc_no_parent_cls, "NoParent", None, Origin::Runtime).unwrap();
    let bc_ns = vm2.space.alloc(bc_no_style_cls, "NoStyle", None, Origin::Runtime).unwrap();
    let set2 = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    set2(&mut vm2, ai_c, "bCloaked", Value::Byte(1));
    set2(&mut vm2, ai_c, "BodyClass", Value::Object(Some(bc_np)));
    set2(&mut vm2, bc_np, "bCloakUseParentData", Value::Bool(false));
    set2(&mut vm2, bc_np, "CloakStyle", Value::Byte(2));
    assert!(is_targetable(&vm2, ai_c, false).unwrap(), "bCloakUseParentData=false skips AnimationParentBody");
    set2(&mut vm2, bc_np, "bCloakUseParentData", Value::Bool(true));
    assert_eq!(not_ported(is_targetable(&vm2, ai_c, false)), CLOAK_MISSING_FIELD);
    set2(&mut vm2, ai_c, "BodyClass", Value::Object(Some(bc_ns)));
    assert_eq!(not_ported(is_targetable(&vm2, ai_c, false)), CLOAK_MISSING_FIELD);
}

#[test]
fn center_radius_los_and_headless_harness_bounds_follow_contract() {
    let mut x = fx_in(ParityMode::Off);
    let ai = x.make("WillowGame.WillowAIPawn");
    let player = x.make("WillowGame.WillowPlayerPawn");
    let gpawn = x.make("GearboxFramework.GearboxPawn");
    let mesh = x.make("Engine.SkeletalMeshComponent");
    let bc = x.make("WillowGame.BodyClassDefinition");

    x.set(ai, "Location", x.vec(100.0, 200.0, 300.0));
    x.set(ai, "BaseEyeHeight", Value::Float(64.0));
    // Mesh == None, no overrides -> center = Location, radius = 0.0, LOS = Location + (0, 0, BaseEyeHeight).
    assert_eq!(auto_aim_center(&x.vm, ai).unwrap(), [100.0, 200.0, 300.0]);
    assert_eq!(auto_aim_radius(&x.vm, ai).unwrap(), 0.0);
    assert_eq!(los_aim_point(&x.vm, ai).unwrap(), [100.0, 200.0, 364.0]);

    // WillowAIPawn overrides: yaw +90 deg (16384) rotates local (+10, 0, +5) to (0, +10, +5) -> center (100, 210, 305).
    x.set(ai, "bOverrideAutoAimOrigin", Value::Bool(true));
    x.set(ai, "AutoAimOriginOverride", x.vec(10.0, 0.0, 5.0));
    x.set(ai, "Rotation", x.rot(0, 16384, 0));
    let c = auto_aim_center(&x.vm, ai).unwrap();
    assert!((c[0] - 100.0).abs() < 1e-4 && (c[1] - 210.0).abs() < 1e-4 && (c[2] - 305.0).abs() < 1e-4, "{c:?}");

    x.set(ai, "bOverrideAutoAimRange", Value::Bool(true));
    x.set(ai, "AutoAimRangeOverride", Value::Float(42.5));
    assert_eq!(auto_aim_radius(&x.vm, ai).unwrap(), 42.5);

    // Without overrides, Mesh.Bounds supplies center and radius.
    x.set(ai, "bOverrideAutoAimOrigin", Value::Bool(false));
    x.set(ai, "bOverrideAutoAimRange", Value::Bool(false));
    x.set(mesh, "Bounds", x.bounds([10.0, 20.0, 30.0], 55.0));
    x.set(ai, "Mesh", Value::Object(Some(mesh)));
    assert_eq!(auto_aim_center(&x.vm, ai).unwrap(), [10.0, 20.0, 30.0]);
    assert_eq!(auto_aim_radius(&x.vm, ai).unwrap(), 55.0);

    // LOS aim point (§2.5): Mesh non-None + BodyClass None -> fallback Location + (0, 0, BaseEyeHeight);
    // Mesh non-None + BodyClass non-None + Mesh.SkeletalMesh == None -> immediate fallback Location + (0, 0, BaseEyeHeight);
    // Mesh.SkeletalMesh != None -> NotPorted(LOS_SOCKET_LOOKUP)!
    assert_eq!(los_aim_point(&x.vm, ai).unwrap(), [100.0, 200.0, 364.0]);
    x.set(ai, "BodyClass", Value::Object(Some(bc)));
    let before_fallback = x.marks();
    assert_eq!(los_aim_point(&x.vm, ai).unwrap(), [100.0, 200.0, 364.0], "SkeletalMesh == None falls back immediately");
    assert_eq!(x.marks(), before_fallback);
    let skel_asset = x.make("Engine.SkeletalMesh");
    x.set(mesh, "SkeletalMesh", Value::Object(Some(skel_asset)));
    assert_eq!(not_ported(los_aim_point(&x.vm, ai)), LOS_SOCKET_LOOKUP);
    // GearboxPawn ignores socket lookup even with Mesh + SkeletalMesh set.
    x.set(gpawn, "Location", x.vec(1.0, 2.0, 3.0));
    x.set(gpawn, "BaseEyeHeight", Value::Float(40.0));
    x.set(gpawn, "Mesh", Value::Object(Some(mesh)));
    assert_eq!(los_aim_point(&x.vm, gpawn).unwrap(), [1.0, 2.0, 43.0]);

    // Hub ruling 2 (2026-12-04-17; review r1 of #842, finding 6): headless harness bounds/override helpers require
    // HeadlessTargetBoundsHarness (Off only), enforce `pawn.Mesh == None` and unattached mesh, validate nested scalar
    // (`array_dim == 1`) fields, log harness input, and never bypass LOS_SOCKET_LOOKUP!
    let ai_nomesh = x.make("WillowGame.WillowAIPawn");
    let standin_mesh = x.make("Engine.SkeletalMeshComponent");
    assert!(set_headless_mesh_bounds(&mut x.vm, ai_nomesh, standin_mesh, [5.0, 6.0, 7.0], 33.0).is_err());
    enable_headless_target_bounds_harness(&mut x.vm).unwrap();

    // Pawn that ALREADY has a mesh: BOTH `set_headless_mesh_bounds` and `set_headless_auto_aim_range_override` refuse!
    let other_mesh = x.make("Engine.SkeletalMeshComponent");
    let before_attached = x.marks();
    assert!(matches!(
        set_headless_mesh_bounds(&mut x.vm, ai, other_mesh, [5.0, 6.0, 7.0], 33.0),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        set_headless_auto_aim_range_override(&mut x.vm, ai, 77.0),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.marks(), before_attached, "existing Mesh refuses with zero writes");

    // Already-attached mesh (`bAttached == true`) refuses with zero writes even when pawn.Mesh == None.
    x.set(other_mesh, "bAttached", Value::Bool(true));
    let before_att_flag = x.marks();
    assert!(matches!(
        set_headless_mesh_bounds(&mut x.vm, ai_nomesh, other_mesh, [5.0, 6.0, 7.0], 33.0),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.marks(), before_att_flag);

    // Valid headless setup when `Mesh == None`:
    let log_before = x.vm.log.len();
    set_headless_auto_aim_range_override(&mut x.vm, ai_nomesh, 77.0).unwrap();
    assert_eq!(auto_aim_radius(&x.vm, ai_nomesh).unwrap(), 77.0);
    set_headless_mesh_bounds(&mut x.vm, ai_nomesh, standin_mesh, [5.0, 6.0, 7.0], 33.0).unwrap();
    assert_eq!(auto_aim_center(&x.vm, ai_nomesh).unwrap(), [5.0, 6.0, 7.0]);
    assert!(x.vm.log[log_before..].iter().any(|l| l.contains("Mesh.Bounds")));
    assert!(x.vm.log[log_before..].iter().any(|l| l.contains("AutoAimRangeOverride")));
    // Once `standin_mesh` is attached to `ai_nomesh`, SkeletalMesh == None falls back cleanly; setting SkeletalMesh -> NotPorted!
    x.set(ai_nomesh, "Location", x.vec(1.0, 2.0, 3.0));
    x.set(ai_nomesh, "BaseEyeHeight", Value::Float(10.0));
    x.set(ai_nomesh, "BodyClass", Value::Object(Some(bc)));
    assert_eq!(los_aim_point(&x.vm, ai_nomesh).unwrap(), [1.0, 2.0, 13.0]);
    x.set(standin_mesh, "SkeletalMesh", Value::Object(Some(skel_asset)));
    assert_eq!(not_ported(los_aim_point(&x.vm, ai_nomesh)), LOS_SOCKET_LOOKUP);

    // Fixed-array nested Bounds fields (`SphereRadius[2]` and `Origin.X[2]`) refuse as VmError::Script with zero writes!
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let mut bad_rad_decl = decl(&mut x.vm, "SphereRadius", PropKind::Float);
    bad_rad_decl.array_dim = 2;
    let bad_b_fields = vec![decl(&mut x.vm, "Origin", PropKind::Struct(x.vec_ty)), bad_rad_decl];
    let bad_b_ty = x.vm.space.classes.define_struct("Test.BadBoundsRad", None, bad_b_fields).unwrap();
    let bad_m_props = vec![decl(&mut x.vm, "Bounds", PropKind::Struct(bad_b_ty))];
    let bad_mesh_cls = x.vm.space.classes.define("Test.BadBoundsMesh", Some(obj_cls), bad_m_props).unwrap();
    let bad_mesh = x.vm.space.alloc(bad_mesh_cls, "BadMesh", None, Origin::Runtime).unwrap();
    let fresh_ai = x.make("WillowGame.WillowAIPawn");
    let before_bad_m = x.marks();
    assert!(matches!(
        set_headless_mesh_bounds(&mut x.vm, fresh_ai, bad_mesh, [1.0, 2.0, 3.0], 10.0),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.marks(), before_bad_m);

    let mut bad_x_decl = decl(&mut x.vm, "X", PropKind::Float);
    bad_x_decl.array_dim = 2;
    let bad_vec_fields = vec![bad_x_decl, decl(&mut x.vm, "Y", PropKind::Float), decl(&mut x.vm, "Z", PropKind::Float)];
    let bad_vec_ty = x.vm.space.classes.define_struct("Test.BadVecArrX", None, bad_vec_fields).unwrap();
    let bad_b2_fields = vec![decl(&mut x.vm, "Origin", PropKind::Struct(bad_vec_ty)), decl(&mut x.vm, "SphereRadius", PropKind::Float)];
    let bad_b2_ty = x.vm.space.classes.define_struct("Test.BadBoundsOriginX", None, bad_b2_fields).unwrap();
    let bad_m2_props = vec![decl(&mut x.vm, "Bounds", PropKind::Struct(bad_b2_ty))];
    let bad_mesh2_cls = x.vm.space.classes.define("Test.BadBoundsMesh2", Some(obj_cls), bad_m2_props).unwrap();
    let bad_mesh2 = x.vm.space.alloc(bad_mesh2_cls, "BadMesh2", None, Origin::Runtime).unwrap();
    let before_bad_m2 = x.marks();
    assert!(matches!(
        set_headless_mesh_bounds(&mut x.vm, fresh_ai, bad_mesh2, [1.0, 2.0, 3.0], 10.0),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.marks(), before_bad_m2);

    // WillowPlayerPawn cannot use set_headless_auto_aim_range_override (AI only).
    assert!(set_headless_auto_aim_range_override(&mut x.vm, player, 10.0).is_err());

    // Reference refuses enabling HeadlessTargetBoundsHarness.
    let mut rfx = fx_in(ParityMode::Reference);
    assert!(enable_headless_target_bounds_harness(&mut rfx.vm).is_err());
}

/// NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md §2.2: full `ITargetable` family dispatch for `WillowProjectile`,
/// `WillowInteractiveObject`, `WillowVehicleBase`/`WillowWeaponPawn`, `WillowVehicle`, and non-`ITargetable` actors.
#[test]
fn itargetable_families_projectile_interactive_vehicle_and_non_targetable() {
    let mut x = fx_in(ParityMode::Off);
    let skel_asset = x.make("Engine.SkeletalMesh");
    let mesh = x.make("Engine.SkeletalMeshComponent");
    x.set(mesh, "Bounds", x.bounds([10.0, 20.0, 30.0], 45.0));

    // 1. WillowProjectile (and subclass WillowServerSideProjectile).
    let proj = x.make("WillowGame.WillowServerSideProjectile");
    x.set(proj, "Location", x.vec(5.0, 6.0, 7.0));
    assert!(!is_auto_aim_target(&x.vm, proj).unwrap());
    x.set(proj, "bAutoAimTarget", Value::Bool(true));
    assert!(is_auto_aim_target(&x.vm, proj).unwrap());
    assert!(is_targetable(&x.vm, proj, false).unwrap());
    assert_eq!(auto_aim_center(&x.vm, proj).unwrap(), [5.0, 6.0, 7.0]);
    assert_eq!(los_aim_point(&x.vm, proj).unwrap(), [5.0, 6.0, 7.0]);
    assert_eq!(auto_aim_radius(&x.vm, proj).unwrap(), 0.0);
    x.set(proj, "MyMeshClone", Value::Object(Some(mesh)));
    assert_eq!(auto_aim_radius(&x.vm, proj).unwrap(), 45.0);

    // 2. WillowInteractiveObject (and subclass).
    let io = x.make("Test.SubInteractiveObject");
    x.set(io, "Location", x.vec(100.0, 200.0, 300.0));
    x.set(io, "Rotation", x.rot(0, 16384, 0));
    assert!(is_auto_aim_target(&x.vm, io).unwrap());
    assert!(is_targetable(&x.vm, io, false).unwrap());
    assert_eq!(auto_aim_center(&x.vm, io).unwrap(), [100.0, 200.0, 300.0]);
    assert_eq!(los_aim_point(&x.vm, io).unwrap(), [100.0, 200.0, 300.0]);
    assert_eq!(not_ported(auto_aim_radius(&x.vm, io)), INTERACTIVE_MULTI_MESH_RADIUS);
    // InteractiveObjectDefinition with non-zero TargetableOffset (rotated by yaw +90 deg) and no socket:
    let io_def = x.make("WillowGame.InteractiveObjectDefinition");
    let none_name = x.vm.space.names.intern("None");
    x.set(io_def, "TargetableSocket", Value::Name(none_name));
    x.set(io_def, "TargetableOffset", x.vec(10.0, 0.0, 5.0));
    x.set(io, "InteractiveObjectDefinition", Value::Object(Some(io_def)));
    let c = auto_aim_center(&x.vm, io).unwrap();
    assert!((c[0] - 100.0).abs() < 1e-4 && (c[1] - 210.0).abs() < 1e-4 && (c[2] - 305.0).abs() < 1e-4, "{c:?}");
    assert_eq!(los_aim_point(&x.vm, io).unwrap(), c);
    // Non-empty TargetableSocket with ObjectMesh.SkeletalMesh == None falls back to offset; with SkeletalMesh -> NotPorted!
    let sock_name = x.vm.space.names.intern("TargetSocket");
    x.set(io_def, "TargetableSocket", Value::Name(sock_name));
    x.set(io, "ObjectMesh", Value::Object(Some(mesh)));
    assert_eq!(auto_aim_center(&x.vm, io).unwrap(), c, "SkeletalMesh == None misses socket and uses offset");
    x.set(mesh, "SkeletalMesh", Value::Object(Some(skel_asset)));
    assert_eq!(not_ported(auto_aim_center(&x.vm, io)), SOCKET_LOOKUP_UNPORTED);
    assert_eq!(not_ported(los_aim_point(&x.vm, io)), SOCKET_LOOKUP_UNPORTED);

    // 3. WillowVehicleBase / WillowWeaponPawn / WillowVehicle.
    let wvb = x.make("WillowGame.WillowVehicleBase");
    let turret = x.make("WillowGame.WillowWeaponPawn");
    let wveh = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    let driver = x.make("WillowGame.WillowPlayerPawn");
    assert!(!is_targetable(&x.vm, wvb, false).unwrap());
    x.set(wvb, "Driver", Value::Object(Some(driver)));
    assert!(is_targetable(&x.vm, wvb, false).unwrap());

    assert_eq!(not_ported(is_auto_aim_target(&x.vm, wveh)), WILLOW_VEHICLE_AUTO_AIM_VISIBILITY);
    let seat_ty = x.vm.space.classes.struct_by_path("WillowGame.WillowVehicle.SeatEntry").unwrap();
    x.set(
        wveh,
        "Seats",
        Value::array(vec![
            Value::structure(seat_ty, vec![Value::Object(Some(wveh))]),
            Value::structure(seat_ty, vec![Value::Object(Some(turret))]),
        ]),
    );
    assert!(!is_targetable(&x.vm, wveh, false).unwrap(), "neither driver nor turret has Driver");
    x.set(turret, "Driver", Value::Object(Some(driver)));
    assert!(is_targetable(&x.vm, wveh, false).unwrap(), "recursing to turret seat returns true");
    // Seat cycle refuses with NotPorted(SEAT_CYCLE).
    let wveh2 = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    x.set(wveh, "Seats", Value::array(vec![Value::structure(seat_ty, vec![Value::Object(Some(wveh2))])]));
    x.set(wveh2, "Seats", Value::array(vec![Value::structure(seat_ty, vec![Value::Object(Some(wveh))])]));
    assert_eq!(not_ported(is_targetable(&x.vm, wveh, false)), SEAT_CYCLE);

    // WillowVehicle.LosAimPoint: falls back when TargetableSocket is None or SkeletalMesh is None, else NotPorted!
    x.set(wveh, "Location", x.vec(1.0, 2.0, 3.0));
    x.set(wveh, "BaseEyeHeight", Value::Float(50.0));
    let vdef = x.make("WillowGame.VehicleClassDefinition");
    x.set(vdef, "TargetableSocket", Value::Name(sock_name));
    x.set(wveh, "VehicleDef", Value::Object(Some(vdef)));
    x.set(wveh, "Mesh", Value::Object(Some(mesh)));
    assert_eq!(not_ported(los_aim_point(&x.vm, wveh)), SOCKET_LOOKUP_UNPORTED);
    x.set(mesh, "SkeletalMesh", Value::Object(None));
    assert_eq!(los_aim_point(&x.vm, wveh).unwrap(), [1.0, 2.0, 53.0]);

    // 4. Non-ITargetable Actor refuses with NotPorted(UNSUPPORTED_TARGET_CLASS) on all 5 queries.
    let plain = x.make("Engine.Actor");
    assert_eq!(not_ported(is_auto_aim_target(&x.vm, plain)), UNSUPPORTED_TARGET_CLASS);
    assert_eq!(not_ported(is_targetable(&x.vm, plain, false)), UNSUPPORTED_TARGET_CLASS);
    assert_eq!(not_ported(auto_aim_center(&x.vm, plain)), UNSUPPORTED_TARGET_CLASS);
    assert_eq!(not_ported(auto_aim_radius(&x.vm, plain)), UNSUPPORTED_TARGET_CLASS);
    assert_eq!(not_ported(los_aim_point(&x.vm, plain)), UNSUPPORTED_TARGET_CLASS);
}

#[test]
fn skipped_direct_inherited_and_nested_properties_refuse_write_free_with_not_read() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};
    use std::sync::atomic::{AtomicU64, Ordering};

    static DIR_ID: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-phaselock-skip-{}-{}",
        std::process::id(),
        DIR_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let engine = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "BoolProperty",
            "ByteProperty",
            "FloatProperty",
            "NameProperty",
            "ObjectProperty",
            "StructProperty",
        ]);
        let object = t.class("Object", 0);
        let vec_st = t.p.add_export_with(Export::new(t.import("ScriptStruct"), "Vector", vec![0u8; 16]));
        t.prop("Float", vec_st, "X", 0, 0);
        t.prop("Float", vec_st, "Y", 0, 0);
        t.prop("Float", vec_st, "Z", 0, 0);
        let actor = t.class("Actor", object);
        t.prop("Bool", actor, "bDeleteMe", 0, 0);
        t.prop("Bool", actor, "bHidden", 0, 0);
        t.prop("Struct", actor, "Location", 0, vec_st);
        let pawn = t.class("Pawn", actor);
        t.prop("Bool", pawn, "bIsInjured", 0, 0);
        t.prop("Bool", pawn, "bIsDead", 0, 0);
        t.prop("Bool", pawn, "bAutoAimTarget", 0, 0);
        t.prop("Object", pawn, "DrivenVehicle", 0, object);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "BoolProperty",
            "ByteProperty",
            "NameProperty",
            "ObjectProperty",
            "StructProperty",
        ]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", eng, "Object");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let pawn = t.p.add_import("Core", "Class", eng, "Pawn");
        let vec_st = t.p.add_import("Core", "ScriptStruct", eng, "Vector");

        let wp = t.class("WillowPawn", pawn);
        let ai = t.class("WillowAIPawn", wp);
        t.prop("Byte", ai, "bCloaked", 0, 0);
        t.prop("Object", ai, "BodyClass", 0, object);

        let io_def = t.class("InteractiveObjectDefinition", object);
        t.prop("Name", io_def, "TargetableSocket", 0, 0);
        t.prop("Struct", io_def, "TargetableOffset", 0, vec_st);
        let io = t.class("WillowInteractiveObject", actor);
        t.prop("Object", io, "InteractiveObjectDefinition", 0, io_def);
        t.prop("Object", io, "ObjectMesh", 0, object);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let wg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let ai_imp = t.p.add_import("Core", "Class", wg, "WillowAIPawn");
        let iodef_imp = t.p.add_import("Core", "Class", wg, "InteractiveObjectDefinition");

        // 1. Direct skip: bDeleteMe & bAutoAimTarget skipped on AI pawn.
        let mut body_direct = ints(&[0]);
        body_direct.extend(t.p.tag("bDeleteMe", "ObjectProperty", &[0x01]));
        body_direct.extend(t.p.tag("bAutoAimTarget", "ObjectProperty", &[0x01]));
        body_direct.extend_from_slice(&t.none);
        t.p.add_export(ai_imp, "AI_DirectSkip", body_direct);

        // 2. Inherited archetype skip on bCloaked (cloak_prop path).
        let mut body_cloak_base = ints(&[0]);
        body_cloak_base.extend(t.p.tag("bCloaked", "ObjectProperty", &[0x01]));
        body_cloak_base.extend_from_slice(&t.none);
        let base_idx = t.p.add_export(ai_imp, "AI_CloakBase", body_cloak_base);
        let mut body_cloak_child = ints(&[0]);
        body_cloak_child.extend_from_slice(&t.none);
        let mut exp_child = Export::new(ai_imp, "AI_CloakInherited", body_cloak_child);
        exp_child.archetype = base_idx;
        t.p.add_export_with(exp_child);

        // 3. Nested struct field skip on InteractiveObjectDefinition.TargetableOffset.
        let mut inner = Vec::new();
        inner.extend(t.p.tag("X", "ObjectProperty", &[0x01]));
        inner.extend_from_slice(&t.none);
        let mut body_iodef = ints(&[0]);
        body_iodef.extend(t.p.struct_tag("TargetableOffset", "Vector", &inner));
        body_iodef.extend_from_slice(&t.none);
        t.p.add_export(iodef_imp, "IODef_NestedSkip", body_iodef);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", engine.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
            ("GD_PhaselockSkip.upk", data.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let _ = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let io_cls = vm.find_class("WillowGame.WillowInteractiveObject").unwrap();

    let ai_direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("GD_PhaselockSkip.AI_DirectSkip").unwrap()).unwrap().unwrap();
    let ai_cloak_inh = vm.defs.find(&mut vm.space, &ObjectPath::parse("GD_PhaselockSkip.AI_CloakInherited").unwrap()).unwrap().unwrap();
    let iodef_nested = vm.defs.find(&mut vm.space, &ObjectPath::parse("GD_PhaselockSkip.IODef_NestedSkip").unwrap()).unwrap().unwrap();

    fn assert_not_read<T: std::fmt::Debug>(res: Result<T, VmError>, needle: &str) {
        match res {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{n:?}");
                assert!(n.what.contains(needle), "{n:?}");
            }
            other => panic!("expected NotRead({needle}), got {other:?}"),
        }
    }

    let before = vm.space.heap.committed_writes();
    assert_not_read(is_alive_and_well(&vm, ai_direct), "bDeleteMe");
    assert_not_read(is_auto_aim_target(&vm, ai_direct), "bAutoAimTarget");
    assert_not_read(is_targetable(&vm, ai_cloak_inh, false), "bCloaked");
    assert_eq!(vm.space.heap.committed_writes(), before);

    let io = vm.instantiate(io_cls, "IO").unwrap();
    let p_def = vm.space.prop(io_cls, "InteractiveObjectDefinition").unwrap();
    vm.space.write(io, PropAddr::scalar(p_def), Value::Object(Some(iodef_nested))).unwrap();
    let before_io = vm.space.heap.committed_writes();
    assert_not_read(auto_aim_center(&vm, io), "TargetableOffset");
    assert_eq!(vm.space.heap.committed_writes(), before_io);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn seats_diamond_dag_memoizes_false_without_false_cycle_and_real_cycle_refuses() {
    let mut x = fx_in(ParityMode::Off);
    let seat_ty = x.vm.space.classes.struct_by_path("WillowGame.WillowVehicle.SeatEntry").unwrap();

    // 32-layer shared/diamond DAG: V_i -> {V_{i+1}, V_{i+1}} (2^32 paths without memoization).
    // Must finish immediately with Ok(false) and must NOT trigger SEAT_CYCLE.
    let layers: Vec<ObjRef> = (0..=32).map(|_| x.make("WillowGame.WillowVehicle_WheeledVehicle")).collect();
    for i in 0..32 {
        let next = layers[i + 1];
        x.set(
            layers[i],
            "Seats",
            Value::array(vec![
                Value::structure(seat_ty, vec![Value::Object(Some(next))]),
                Value::structure(seat_ty, vec![Value::Object(Some(next))]),
            ]),
        );
    }
    assert!(!is_targetable(&x.vm, layers[0], false).unwrap());

    // A non-trivial diamond V0 -> {V1, V2}, V1 -> V3, V2 -> V3 with a later real cycle V2 -> V4 -> V0
    // still detects the real cycle and refuses with NotPorted(SEAT_CYCLE).
    let v0 = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    let v1 = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    let v2 = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    let v3 = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    let v4 = x.make("WillowGame.WillowVehicle_WheeledVehicle");
    x.set(
        v0,
        "Seats",
        Value::array(vec![
            Value::structure(seat_ty, vec![Value::Object(Some(v1))]),
            Value::structure(seat_ty, vec![Value::Object(Some(v2))]),
        ]),
    );
    x.set(v1, "Seats", Value::array(vec![Value::structure(seat_ty, vec![Value::Object(Some(v3))])]));
    x.set(v2, "Seats", Value::array(vec![Value::structure(seat_ty, vec![Value::Object(Some(v3))])]));
    assert!(!is_targetable(&x.vm, v0, false).unwrap(), "acyclic diamond returns Ok(false)");

    x.set(
        v2,
        "Seats",
        Value::array(vec![
            Value::structure(seat_ty, vec![Value::Object(Some(v3))]),
            Value::structure(seat_ty, vec![Value::Object(Some(v4))]),
        ]),
    );
    x.set(v4, "Seats", Value::array(vec![Value::structure(seat_ty, vec![Value::Object(Some(v0))])]));
    assert_eq!(not_ported(is_targetable(&x.vm, v0, false)), SEAT_CYCLE);
}
