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
    ];
    vm.space
        .classes
        .define("Engine.SkeletalMeshComponent", Some(obj), mesh_props)
        .unwrap();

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
    vm.space.classes.define("Engine.Vehicle", Some(actor), vec![]).unwrap();

    let pawn_props = vec![
        decl(&mut vm, "bIsInjured", PropKind::Bool),
        decl(&mut vm, "bIsDead", PropKind::Bool),
        decl(&mut vm, "bAutoAimTarget", PropKind::Bool),
        decl(&mut vm, "DrivenVehicle", o.clone()),
        decl(&mut vm, "Mesh", o.clone()),
        decl(&mut vm, "BaseEyeHeight", PropKind::Float),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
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

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "expected NotRead, got {n:?}");
            n.what.to_string()
        }
        other => panic!("expected NotYet(NotRead), got {other:?}"),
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

    // Non-pawn -> NotRead; cold pawn -> NotRead (never loads); array_dim != 1 -> VmError::Script.
    let pawn_method = x.vm.find_function(BASE_IS_ALIVE_AND_WELL_KEY).unwrap();
    let actor = x.make("Engine.Actor");
    assert_eq!(not_read(x.vm.call(pawn_method, Some(actor), vec![])), UNSUPPORTED_ALIVE_CLASS);
    let cold = x.lazy("WillowGame.WillowAIPawn");
    let before_cold = x.marks();
    not_read(x.vm.call(pawn_method, Some(cold), vec![]));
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
fn is_auto_aim_target_checks_hidden_on_ai_and_refuses_driven_vehicle() {
    let mut x = fx_in(ParityMode::Off);
    let ai = x.make("WillowGame.WillowAIPawn");
    let player = x.make("WillowGame.WillowPlayerPawn");
    let veh = x.make("Engine.Vehicle");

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

    // Review r1 of #842 (finding 4): non-None DrivenVehicle refuses NotRead BEFORE returning false on hidden AI pawn
    // or bAutoAimTarget == false!
    x.set(ai, "DrivenVehicle", Value::Object(Some(veh)));
    assert_eq!(not_read(is_auto_aim_target(&x.vm, ai)), DRIVEN_VEHICLE_AUTO_AIM, "hidden AI + DrivenVehicle -> NotRead");
    x.set(ai, "bHidden", Value::Bool(false));
    x.set(ai, "bAutoAimTarget", Value::Bool(false));
    assert_eq!(not_read(is_auto_aim_target(&x.vm, ai)), DRIVEN_VEHICLE_AUTO_AIM, "!bAutoAimTarget AI + DrivenVehicle -> NotRead");
    x.set(player, "bAutoAimTarget", Value::Bool(false));
    x.set(player, "DrivenVehicle", Value::Object(Some(veh)));
    assert_eq!(not_read(is_auto_aim_target(&x.vm, player)), DRIVEN_VEHICLE_AUTO_AIM, "!bAutoAimTarget player + DrivenVehicle -> NotRead");

    // Clear DrivenVehicle -> normal true/false behavior.
    x.set(ai, "DrivenVehicle", Value::Object(None));
    x.set(ai, "bAutoAimTarget", Value::Bool(true));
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

    // Cycle in AnimationParentBody while bCloakUseParentData is set -> NotRead.
    x.set(parent_bc, "bCloakUseParentData", Value::Bool(true));
    x.set(parent_bc, "AnimationParentBody", Value::Object(Some(child_bc)));
    assert_eq!(not_read(is_targetable(&x.vm, ai, false)), CLOAK_PARENT_CYCLE);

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
    // With ignore_cloak=false, missing bCloaked returns NotRead (NOT Script)!
    assert_eq!(not_read(is_targetable(&vm2, ai_min, false)), CLOAK_MISSING_FIELD);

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
    assert_eq!(not_read(is_targetable(&vm2, ai_c, false)), CLOAK_MISSING_FIELD);
    set2(&mut vm2, ai_c, "BodyClass", Value::Object(Some(bc_ns)));
    assert_eq!(not_read(is_targetable(&vm2, ai_c, false)), CLOAK_MISSING_FIELD);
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

    // LOS aim point: Mesh non-None + BodyClass None -> fallback Location + (0, 0, BaseEyeHeight);
    // Mesh non-None + BodyClass non-None -> NotRead(LOS_SOCKET_LOOKUP)!
    assert_eq!(los_aim_point(&x.vm, ai).unwrap(), [100.0, 200.0, 364.0]);
    x.set(ai, "BodyClass", Value::Object(Some(bc)));
    assert_eq!(not_read(los_aim_point(&x.vm, ai)), LOS_SOCKET_LOOKUP);
    // GearboxPawn ignores socket lookup even with Mesh set.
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
    // Once `standin_mesh` is attached to `ai_nomesh`, LOS_SOCKET_LOOKUP still refuses when BodyClass is set!
    x.set(ai_nomesh, "BodyClass", Value::Object(Some(bc)));
    assert_eq!(not_read(los_aim_point(&x.vm, ai_nomesh)), LOS_SOCKET_LOOKUP);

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
