//! Synthetic unit tests for `crates/ow-host/src/interact.rs` (lane H-INTERACT; AGENTS.md rule 9: synthetic fixtures
//! only). Covers Links 6, 7, 9, 10-12, H4 collision occlusion, write-free/load-free preflight, strict scalar/finite
//! validation, `"stopped after partial writes: "` tagging, and `ParityMode::Reference` invariance.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::{DetSet, Missing, NotYet, ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_inventory::pickup_targeting::Outcome as PickupTargetingOutcome;
use ow_mission::tracker::{MissionError, MissionSystem, Status};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, EnumId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::PackageBuilder;
use ow_package::testkit::reflect::{Declarations, PropSpec};
use ow_vm::api::{FunctionDecl, NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;
use ow_world::pools::Counters;
use ow_world::world::{BalanceState, World};

use super::*;
use crate::movement::Brush;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------------------------------------------
// Synthetic VM, geometry, and class builders
// ---------------------------------------------------------------------------------------------------------------

fn empty_collision() -> Rc<CollisionWorld> {
    Rc::new(CollisionWorld::new(Vec::new()))
}

fn collision_with_box(lo: V3, hi: V3) -> Rc<CollisionWorld> {
    let points: Vec<_> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    let brush = Brush::from_hull(&points, &[], 0).expect("box brush");
    Rc::new(CollisionWorld::new(vec![brush]))
}

fn fresh_vm(parity: ParityMode) -> Vm {
    let attrs = Rc::new(AttributeSystem::standard().expect("standard attrs"));
    let defs = DefStore::new_empty();
    Vm::new(ObjectSpace::new(), defs, attrs, parity)
}

fn default_balance() -> BalanceState {
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(8),
        GameStage(8),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .expect("balance snapshot");
    BalanceState::new(snap)
}

fn pdecl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    let n = space.names.intern(name);
    PropertyDecl::new(n, kind)
}

fn pdecl_dim(space: &mut ObjectSpace, name: &str, kind: PropKind, dim: i32) -> PropertyDecl {
    let n = space.names.intern(name);
    let mut d = PropertyDecl::new(n, kind);
    d.array_dim = dim;
    d
}

fn vec_val(ty: StructId, x: f32, y: f32, z: f32) -> Value {
    Value::Struct(Rc::new(StructValue {
        ty,
        fields: vec![Value::Float(x), Value::Float(y), Value::Float(z)],
    }))
}

fn write_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, val: Value) {
    let c = space.heap.get(o).expect("live").class;
    let p = space.prop(c, name).expect("prop exists");
    space.write(o, PropAddr::scalar(p), val).expect("write prop");
}

fn read_obj(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<ObjRef> {
    let c = space.heap.get(o).expect("live").class;
    let p = space.prop(c, name).expect("prop exists");
    match space.read(o, PropAddr::scalar(p)).expect("read prop") {
        Value::Object(v) | Value::Interface(v) => *v,
        other => panic!("expected object for {name}, got {other:?}"),
    }
}

fn alloc_obj(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.instantiate(class, name).expect("instantiate")
}

/// Registers a native-backed synthetic method on `class` (optionally in `state`) so `find_loaded_method` and
/// `vm.call` find and execute it cleanly with zero package loads.
fn register_method(
    vm: &mut Vm,
    class: ClassId,
    class_path: &str,
    method_name: &str,
    state: Option<&str>,
    params: Vec<(&str, PropKind)>,
    ret_kind: Option<PropKind>,
    handler: NativeFn,
) -> FuncId {
    let full = match state {
        Some(st) => format!("{class_path}.{st}.{method_name}"),
        None => format!("{class_path}.{method_name}"),
    };
    let key = format!("test.{full}");
    let mut decl = FunctionDecl::script(ObjectPath::parse(&full).expect("func path"));
    decl.owner = Some(class);
    decl.native_key = Some(key.clone());
    for (pname, kind) in params {
        let n = vm.space.names.intern(pname);
        decl.params.push(PropertyDecl::new(n, kind));
    }
    if let Some(rk) = ret_kind {
        let n = vm.space.names.intern("ReturnValue");
        decl.result = Some(PropertyDecl::new(n, rk));
    }
    let fid = vm.declare_function(decl).expect("declare_function");
    vm.register_native(&key, handler).expect("register_native");
    vm.declare_method(class, method_name, state, fid)
        .expect("declare_method");
    fid
}

/// Core synthetic class hierarchy covering pickups, HUD targeting, Phaselock, and interactive objects.
struct InteractFixture {
    vec_ty: StructId,
    weap_def_data_ty: StructId,
    actor_cls: ClassId,
    pawn_cls: ClassId,
    player_pawn_cls: ClassId,
    ai_pawn_cls: ClassId,
    controller_cls: ClassId,
    player_controller_cls: ClassId,
    inv_mgr_cls: ClassId,
    inventory_cls: ClassId,
    weapon_cls: ClassId,
    item_def_cls: ClassId,
    pickup_cls: ClassId,
    hud_cls: ClassId,
    hud_def_cls: ClassId,
    globals_cls: ClassId,
    globals_def_cls: ClassId,
    world_info_cls: ClassId,
    lift_skill_cls: ClassId,
    phaselock_state_enum: EnumId,
    pool_cls: ClassId,
    interactive_cls: ClassId,
}

impl InteractFixture {
    fn define(vm: &mut Vm) -> Self {
        let s = &mut vm.space;

        // Structs
        let vec_fields = vec![
            pdecl(s, "X", PropKind::Float),
            pdecl(s, "Y", PropKind::Float),
            pdecl(s, "Z", PropKind::Float),
        ];
        let vec_ty = s
            .classes
            .define_struct("Core.Object.Vector", None, vec_fields)
            .expect("Vector");

        let rot_fields = vec![
            pdecl(s, "Pitch", PropKind::Int),
            pdecl(s, "Yaw", PropKind::Int),
            pdecl(s, "Roll", PropKind::Int),
        ];
        let rot_ty = s
            .classes
            .define_struct("Core.Object.Rotator", None, rot_fields)
            .expect("Rotator");

        // Pre-declare cyclic classes with `declare` so property kinds can reference them cleanly.
        let object_cls = s.classes.define("Core.Object", None, vec![]).expect("Object");
        let actor_id = s.classes.declare("Engine.Actor").expect("declare Actor");
        let wi_id = s.classes.declare("Engine.WorldInfo").expect("declare WorldInfo");
        let inv_mgr_id = s
            .classes
            .declare("WillowGame.WillowInventoryManager")
            .expect("declare InvMgr");
        let inventory_id = s
            .classes
            .declare("Engine.WillowInventory")
            .expect("declare WillowInventory");
        let item_def_props = vec![pdecl(s, "PickupFlagOffset", PropKind::Struct(vec_ty))];
        let item_def_cls = s
            .classes
            .define("WillowGame.InventoryDefinition", Some(object_cls), item_def_props)
            .expect("InventoryDefinition");
        let pawn_id = s.classes.declare("Engine.Pawn").expect("declare Pawn");
        let hud_def_props = vec![pdecl(s, "PickupRange", PropKind::Float)];
        let hud_def_cls = s
            .classes
            .define("WillowGame.HUDDefinition", Some(object_cls), hud_def_props)
            .expect("HUDDefinition");
        let hud_id = s.classes.declare("WillowGame.WillowHUD").expect("declare WillowHUD");
        let pickup_id = s
            .classes
            .declare("WillowGame.WillowPickup")
            .expect("declare WillowPickup");
        let ctrl_id = s.classes.declare("Engine.Controller").expect("declare Controller");
        let pc_id = s
            .classes
            .declare("WillowGame.WillowPlayerController")
            .expect("declare WillowPlayerController");

        let actor_props = vec![
            pdecl(s, "Location", PropKind::Struct(vec_ty)),
            pdecl(s, "Rotation", PropKind::Struct(rot_ty)),
            pdecl(s, "Base", PropKind::Object { class: actor_id }),
            pdecl(s, "bDeleteMe", PropKind::Bool),
            pdecl(s, "LifeSpan", PropKind::Float),
            pdecl(s, "Components", PropKind::Array(Box::new(PropKind::Object { class: object_cls }))),
            pdecl(s, "WorldInfo", PropKind::Object { class: wi_id }),
        ];
        let actor_cls = s
            .classes
            .define("Engine.Actor", Some(object_cls), actor_props)
            .expect("Actor");

        let wi_props = vec![pdecl(s, "NetMode", PropKind::Byte { enum_: None })];
        let world_info_cls = s
            .classes
            .define("Engine.WorldInfo", Some(actor_cls), wi_props)
            .expect("WorldInfo");

        let inventory_props = vec![
            pdecl(s, "Inventory", PropKind::Object { class: inventory_id }),
            pdecl(s, "Owner", PropKind::Object { class: actor_cls }),
            pdecl(s, "Definition", PropKind::Object { class: item_def_cls }),
        ];
        let inventory_cls = s
            .classes
            .define("Engine.WillowInventory", Some(actor_cls), inventory_props)
            .expect("WillowInventory");

        let inv_mgr_props = vec![pdecl(s, "InventoryChain", PropKind::Object { class: inventory_cls })];
        let inv_mgr_cls = s
            .classes
            .define("WillowGame.WillowInventoryManager", Some(actor_cls), inv_mgr_props)
            .expect("WillowInventoryManager");

        let weap_def_data_fields = vec![
            pdecl(s, "WeaponTypeDefinition", PropKind::Object { class: item_def_cls }),
            pdecl(s, "ManufacturerDefinition", PropKind::Object { class: object_cls }),
        ];
        let weap_def_data_ty = s
            .classes
            .define_struct("WillowGame.WillowWeapon.WeaponDefinitionData", None, weap_def_data_fields)
            .expect("WeaponDefinitionData");

        let weapon_props = vec![
            pdecl(s, "DefinitionData", PropKind::Struct(weap_def_data_ty)),
            pdecl(s, "WeaponTypeDefinition", PropKind::Object { class: item_def_cls }),
        ];
        let weapon_cls = s
            .classes
            .define("WillowGame.WillowWeapon", Some(inventory_cls), weapon_props)
            .expect("WillowWeapon");

        let pawn_props = vec![
            pdecl(s, "bIsDead", PropKind::Bool),
            pdecl(s, "bIsInjured", PropKind::Bool),
            pdecl(s, "InvManager", PropKind::Object { class: inv_mgr_id }),
            pdecl(s, "DrivenVehicle", PropKind::Object { class: pawn_id }),
        ];
        let pawn_cls = s
            .classes
            .define("Engine.Pawn", Some(actor_cls), pawn_props)
            .expect("Pawn");

        let player_pawn_cls = s
            .classes
            .define("WillowGame.WillowPlayerPawn", Some(pawn_cls), vec![])
            .expect("WillowPlayerPawn");
        let ai_pawn_cls = s
            .classes
            .define("WillowGame.WillowAIPawn", Some(pawn_cls), vec![])
            .expect("WillowAIPawn");

        let pool_props = vec![
            pdecl(s, "CurrentValue", PropKind::Float),
            pdecl(s, "MaxValue", PropKind::Float),
            pdecl(s, "MinValue", PropKind::Float),
            pdecl(s, "LastCurrentValue", PropKind::Float),
            pdecl(s, "LastMaxValue", PropKind::Float),
            pdecl(s, "LastMinValue", PropKind::Float),
            pdecl(s, "RegenerationPool", PropKind::Object { class: object_cls }),
            pdecl(s, "RegenerationDisabled", PropKind::Int),
            pdecl(s, "ActiveRegenerationRate", PropKind::Float),
            pdecl(s, "PassiveRegenerationRate", PropKind::Float),
            pdecl(s, "ConsumptionRate", PropKind::Float),
            pdecl(s, "OnIdleRegenerationRate", PropKind::Float),
            pdecl(s, "OnIdleRegenerationDelay", PropKind::Float),
            pdecl(s, "PoolIdleDelayStartTime", PropKind::Float),
            pdecl(s, "RateRemainder", PropKind::Float),
            pdecl(s, "Definition", PropKind::Object { class: object_cls }),
            pdecl(s, "bIsAuthoritative", PropKind::Bool),
            pdecl(s, "bResetIdleDelayOnChange", PropKind::Bool),
            pdecl(s, "OnAutoDepleted", PropKind::Bool),
        ];
        let pool_cls = s
            .classes
            .define("Engine.ResourcePool", Some(object_cls), pool_props)
            .expect("ResourcePool");

        let pickup_props = vec![
            pdecl(s, "bPickupable", PropKind::Bool),
            pdecl(s, "Inventory", PropKind::Object { class: inventory_cls }),
            pdecl(s, "bHasPickupParticleOffset", PropKind::Bool),
            pdecl(s, "PickupParticleOffset", PropKind::Struct(vec_ty)),
            pdecl(s, "PickupShrinkDuration", PropKind::Float),
        ];
        let pickup_cls = s
            .classes
            .define("WillowGame.WillowPickup", Some(actor_cls), pickup_props)
            .expect("WillowPickup");

        let ctrl_props = vec![pdecl(s, "Pawn", PropKind::Object { class: pawn_cls })];
        let controller_cls = s
            .classes
            .define("Engine.Controller", Some(actor_cls), ctrl_props)
            .expect("Controller");

        let pc_props = vec![
            pdecl(s, "myHUD", PropKind::Object { class: hud_id }),
            pdecl(s, "Player", PropKind::Object { class: object_cls }),
            pdecl(s, "CurrentSeenPickupable", PropKind::Object { class: pickup_id }),
            pdecl(s, "CurrentTouchedPickupable", PropKind::Object { class: pickup_id }),
            pdecl(s, "ActionSkillCooldownPool", PropKind::Object { class: pool_cls }),
        ];
        let player_controller_cls = s
            .classes
            .define("WillowGame.WillowPlayerController", Some(controller_cls), pc_props)
            .expect("WillowPlayerController");

        let hud_props = vec![
            pdecl(s, "PlayerOwner", PropKind::Object { class: pc_id }),
            pdecl(s, "WPlayerOwner", PropKind::Object { class: pc_id }),
            pdecl(s, "HUDDef", PropKind::Object { class: hud_def_cls }),
            pdecl(s, "ClosestPickup", PropKind::Object { class: pickup_cls }),
            pdecl(s, "SavedLookAtInventory", PropKind::Object { class: inventory_cls }),
            pdecl(s, "CachedHoverPickup", PropKind::Object { class: pickup_cls }),
            pdecl(s, "CachedBestPickup", PropKind::Object { class: pickup_cls }),
            pdecl(s, "MaxNumPickups", PropKind::Int),
        ];
        let hud_cls = s
            .classes
            .define("WillowGame.WillowHUD", Some(actor_cls), hud_props)
            .expect("WillowHUD");

        let globals_def_props = vec![
            pdecl(s, "PartItemHover", PropKind::Object { class: object_cls }),
            pdecl(s, "HoverWidthPickup", PropKind::Float),
            pdecl(s, "ItemHoverProjectionHeight", PropKind::Float),
        ];
        let globals_def_cls = s
            .classes
            .define("WillowGame.GlobalsDefinition", Some(object_cls), globals_def_props)
            .expect("GlobalsDefinition");

        let globals_props = vec![
            pdecl(s, "TheGlobalsDefinition", PropKind::Object { class: globals_def_cls }),
            pdecl(
                s,
                "PickupList",
                PropKind::Array(Box::new(PropKind::Object { class: pickup_cls })),
            ),
        ];
        let globals_cls = s
            .classes
            .define("WillowGame.WillowGlobals", Some(object_cls), globals_props)
            .expect("WillowGlobals");

        let enum_vals: Vec<_> = ["EPLS_None", "EPLS_Intro", "EPLS_Locked", "EPLS_Outro"]
            .into_iter()
            .map(|n| s.names.intern(n))
            .collect();
        let phaselock_state_enum = s
            .classes
            .define_enum("WillowGame.LiftActionSkill.EPhaselockState", enum_vals)
            .expect("EPhaselockState");

        let action_skill_props = vec![pdecl(s, "SkillDuration", PropKind::Float)];
        let action_skill_cls = s
            .classes
            .define("WillowGame.ActionSkill", Some(actor_cls), action_skill_props)
            .expect("ActionSkill");

        let lift_skill_props = vec![
            pdecl(s, "LiftedPawn", PropKind::Object { class: pawn_cls }),
            pdecl(
                s,
                "CurrentState",
                PropKind::Byte {
                    enum_: Some(phaselock_state_enum),
                },
            ),
        ];
        let lift_skill_cls = s
            .classes
            .define("WillowGame.LiftActionSkill", Some(action_skill_cls), lift_skill_props)
            .expect("LiftActionSkill");

        let interactive_props = vec![pdecl_dim(s, "bCanBeUsed", PropKind::Bool, 2)];
        let interactive_cls = s
            .classes
            .define("WillowGame.WillowInteractiveObject", Some(actor_cls), interactive_props)
            .expect("WillowInteractiveObject");

        assert_eq!(ctrl_id, controller_cls);

        Self {
            vec_ty,
            weap_def_data_ty,
            actor_cls,
            pawn_cls,
            player_pawn_cls,
            ai_pawn_cls,
            controller_cls,
            player_controller_cls,
            inv_mgr_cls,
            inventory_cls,
            weapon_cls,
            item_def_cls,
            pickup_cls,
            hud_cls,
            hud_def_cls,
            globals_cls,
            globals_def_cls,
            world_info_cls,
            lift_skill_cls,
            phaselock_state_enum,
            pool_cls,
            interactive_cls,
        }
    }

    fn make_world(parity: ParityMode) -> (World, Self) {
        let mut vm = fresh_vm(parity);
        let fx = Self::define(&mut vm);
        let world = World::new(vm, default_balance(), &[]).expect("world");
        (world, fx)
    }

    fn spawn_pickup(&self, vm: &mut Vm, name: &str, loc: [f32; 3], item: ObjRef) -> ObjRef {
        let p = alloc_obj(vm, self.pickup_cls, name);
        write_prop(&mut vm.space, p, "Location", vec_val(self.vec_ty, loc[0], loc[1], loc[2]));
        write_prop(&mut vm.space, p, "bPickupable", Value::Bool(true));
        write_prop(&mut vm.space, p, "Inventory", Value::Object(Some(item)));
        write_prop(&mut vm.space, p, "LifeSpan", Value::Float(0.0));
        let st = vm.space.names.intern("Pickup");
        vm.space.heap.get_mut(p).expect("live").state = Some(st);
        p
    }

    fn alloc_pickup_default(&self, vm: &mut Vm) -> ObjRef {
        let cdo = vm
            .space
            .alloc(
                self.pickup_cls,
                "Default__WillowPickup",
                None,
                Origin::Default { class: self.pickup_cls },
            )
            .expect("alloc pickup CDO");
        write_prop(&mut vm.space, cdo, "PickupShrinkDuration", Value::Float(15.0));
        cdo
    }

    /// Binds native getters required by `ow_inventory::pickup_targeting`:
    /// `WillowGlobals.GetGlobalsDefinition` and `Engine.WillowInventory.GetInventoryDefinition`.
    fn bind_targeting_getters(&self, vm: &mut Vm) {
        let mut gd_decl = FunctionDecl::script(
            ObjectPath::parse("WillowGame.WillowGlobals.GetGlobalsDefinition").expect("path"),
        );
        gd_decl.owner = Some(self.globals_cls);
        gd_decl.native_key = Some("WillowGlobals.GetGlobalsDefinition()".to_string());
        let gd_f = vm.declare_function(gd_decl).expect("decl gd");
        vm.declare_method(self.globals_cls, "GetGlobalsDefinition", None, gd_f)
            .expect("method gd");

        let mut id_decl = FunctionDecl::script(
            ObjectPath::parse("Engine.WillowInventory.GetInventoryDefinition").expect("path"),
        );
        id_decl.owner = Some(self.inventory_cls);
        id_decl.native_key = Some("WillowInventory.GetInventoryDefinition()".to_string());
        let id_f = vm.declare_function(id_decl).expect("decl id");
        vm.declare_method(self.inventory_cls, "GetInventoryDefinition", None, id_f)
            .expect("method id");
    }

    /// Registers synthetic `SawPickupable`, `ClearSeenPickupable`, `Touch` (in `Pickup` state), and
    /// `PickupSomething(bEquip)` methods matching the real script field effects of Links 6 & 7.
    fn bind_pickup_methods(&self, vm: &mut Vm) {
        let pickup_cls = self.pickup_cls;
        let pawn_cls = self.pawn_cls;
        let controller_cls = self.player_controller_cls;

        register_method(
            vm,
            controller_cls,
            "WillowGame.WillowPlayerController",
            "SawPickupable",
            None,
            vec![("Pickup", PropKind::Object { class: pickup_cls })],
            None,
            Rc::new(|c: &mut NativeCall<'_>| {
                let this = c.this.expect("controller");
                let pickup = match c.arg(0)? {
                    Value::Object(o) | Value::Interface(o) => *o,
                    _ => None,
                };
                write_prop(&mut c.vm.space, this, "CurrentSeenPickupable", Value::Object(pickup));
                Ok(Value::None)
            }),
        );

        register_method(
            vm,
            controller_cls,
            "WillowGame.WillowPlayerController",
            "ClearSeenPickupable",
            None,
            vec![],
            None,
            Rc::new(|c: &mut NativeCall<'_>| {
                let this = c.this.expect("controller");
                write_prop(&mut c.vm.space, this, "CurrentSeenPickupable", Value::Object(None));
                Ok(Value::None)
            }),
        );

        // `Pickup.Touch(Other)` sets the touching pawn's controller's `CurrentTouchedPickupable`.
        register_method(
            vm,
            pickup_cls,
            "WillowGame.WillowPickup",
            "Touch",
            Some("Pickup"),
            vec![("Other", PropKind::Object { class: pawn_cls })],
            None,
            Rc::new(|c: &mut NativeCall<'_>| {
                let pickup = c.this.expect("pickup");
                let other = match c.arg(0)? {
                    Value::Object(Some(p)) => *p,
                    _ => return Ok(Value::None),
                };
                let ctrl = c
                    .vm
                    .space
                    .heap
                    .handles()
                    .into_iter()
                    .find(|&obj| {
                        let cls = c.vm.space.heap.get(obj).map(|h| h.class).ok();
                        cls.and_then(|cl| c.vm.space.prop(cl, "Pawn")).is_some_and(|p| {
                            matches!(c.vm.space.read(obj, PropAddr::scalar(p)), Ok(Value::Object(Some(pw))) if *pw == other)
                        })
                    });
                if let Some(ctrl) = ctrl {
                    write_prop(
                        &mut c.vm.space,
                        ctrl,
                        "CurrentTouchedPickupable",
                        Value::Object(Some(pickup)),
                    );
                }
                Ok(Value::None)
            }),
        );

        // `WillowPlayerController.PickupSomething(bEquip)` prefers `CurrentSeenPickupable` over
        // `CurrentTouchedPickupable`, transfers `pickup.Inventory` into `Pawn.InvManager.InventoryChain`,
        // sets `item.Owner = pawn`, and marks the taken pickup destroyed (leaving any decoy untouched).
        register_method(
            vm,
            controller_cls,
            "WillowGame.WillowPlayerController",
            "PickupSomething",
            None,
            vec![("bEquip", PropKind::Bool)],
            None,
            Rc::new(|c: &mut NativeCall<'_>| {
                let ctrl = c.this.expect("controller");
                let seen = read_obj(&c.vm.space, ctrl, "CurrentSeenPickupable");
                let touched = read_obj(&c.vm.space, ctrl, "CurrentTouchedPickupable");
                let Some(chosen) = seen.or(touched) else {
                    return Ok(Value::None);
                };
                let pawn = read_obj(&c.vm.space, ctrl, "Pawn").expect("pawn");
                let mgr = read_obj(&c.vm.space, pawn, "InvManager").expect("inv mgr");
                if let Some(item) = read_obj(&c.vm.space, chosen, "Inventory") {
                    let prev_head = read_obj(&c.vm.space, mgr, "InventoryChain");
                    write_prop(&mut c.vm.space, item, "Inventory", Value::Object(prev_head));
                    write_prop(&mut c.vm.space, item, "Owner", Value::Object(Some(pawn)));
                    write_prop(&mut c.vm.space, mgr, "InventoryChain", Value::Object(Some(item)));
                    write_prop(&mut c.vm.space, chosen, "Inventory", Value::Object(None));
                }
                write_prop(&mut c.vm.space, chosen, "bPickupable", Value::Bool(false));
                c.vm.space.heap.destroy(chosen)?;
                if seen == Some(chosen) {
                    write_prop(&mut c.vm.space, ctrl, "CurrentSeenPickupable", Value::Object(None));
                }
                if touched == Some(chosen) {
                    write_prop(&mut c.vm.space, ctrl, "CurrentTouchedPickupable", Value::Object(None));
                }
                Ok(Value::None)
            }),
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Link 6 tests: single pickup touch, take, and equip
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn link6_single_pickup_touch_and_take() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;
    fx.bind_pickup_methods(vm);

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let mgr = alloc_obj(vm, fx.inv_mgr_cls, "MayaInvMgr");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    write_prop(&mut vm.space, pawn, "InvManager", Value::Object(Some(mgr)));
    write_prop(&mut vm.space, ctrl, "Pawn", Value::Object(Some(pawn)));

    let gun = alloc_obj(vm, fx.weapon_cls, "LootPistol");
    let pickup = fx.spawn_pickup(vm, "LootPickup", [150.0, 0.0, 0.0], gun);

    let interact = HostInteract::new(empty_collision());

    // Before touching or aiming: take_pickup returns NothingToTake with zero writes.
    let before = Counters::read(vm);
    assert_eq!(
        interact.take_pickup(vm, ctrl, false).expect("idle take"),
        PickupTakeOutcome::NothingToTake
    );
    assert_eq!(Counters::read(vm), before, "NothingToTake must perform zero writes");

    // Touch the pickup in its Pickup state, then take it.
    interact.touch_pickup(vm, pickup, pawn).expect("touch_pickup");
    assert_eq!(read_obj(&vm.space, ctrl, "CurrentTouchedPickupable"), Some(pickup));

    let took = interact.take_pickup(vm, ctrl, true).expect("take_pickup");
    assert_eq!(
        took,
        PickupTakeOutcome::Attempted {
            target_pickup: pickup,
            inventory_item: Some(gun),
            equip_requested: true,
            pickup_destroyed: true,
            item_in_inventory: true,
        }
    );
    assert_eq!(read_obj(&vm.space, gun, "Owner"), Some(pawn));
    assert!(ow_world::actors::is_destroyed(&vm.space, pickup).expect("destroyed check"));
}

// ---------------------------------------------------------------------------------------------------------------
// Link 7 tests: aimed-vs-nearest decoy pickup + real HUD targeting + H4 collision occlusion
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn link7_select_aimed_pickup_prefers_aimed_over_closer_decoy_and_respects_h4_wall() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let aimed_gun = alloc_obj(vm, fx.weapon_cls, "AimedGun");
    let decoy_gun = alloc_obj(vm, fx.weapon_cls, "DecoyGun");
    // Exact Link 7 fixture positions from slice_pickup.rs: aimed 150 uu ahead (+X), closer decoy 45 uu right (+Y).
    let aimed = fx.spawn_pickup(vm, "AimedPickup", [150.0, 0.0, 0.0], aimed_gun);
    let decoy = fx.spawn_pickup(vm, "DecoyPickup", [0.0, 45.0, 0.0], decoy_gun);

    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 20.0], [1.0, 0.0, 0.0]).expect("aim pose");
    let clear_interact = HostInteract::new(empty_collision());
    let before = Counters::read(vm);
    let picked = clear_interact
        .select_aimed_pickup(vm, pose, &[decoy, aimed])
        .expect("select aimed");
    assert_eq!(Counters::read(vm), before, "select_aimed_pickup must be write-free and load-free");
    let picked = picked.expect("should select aimed pickup");
    assert_eq!(picked.pickup, aimed, "aimed pickup must win over closer off-axis decoy");
    assert!(picked.score > 0.0);

    // Place a solid H4 brush wall at x = 70..80 between eye and aimed pickup (150 uu > 0.25 * 400 uu).
    let blocked_interact = HostInteract::new(collision_with_box([70.0, -50.0, -50.0], [80.0, 50.0, 100.0]));
    let blocked = blocked_interact
        .select_aimed_pickup(vm, pose, &[decoy, aimed])
        .expect("select blocked");
    assert_eq!(blocked, None, "H4 wall must occlude the aimed pickup while decoy stays off-axis");
}

#[test]
fn link7_use_aimed_pickup_runs_real_hud_targeting_and_takes_aimed_not_touched_decoy() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let query = world.query();
    let actors = world.actors();
    let vm = &mut world.vm;
    fx.bind_targeting_getters(vm);
    fx.bind_pickup_methods(vm);

    // Set up globals, HUD, player pawn, controller, aimed gun, and closer decoy gun.
    let globals = alloc_obj(vm, fx.globals_cls, "Globals");
    let globals_def = alloc_obj(vm, fx.globals_def_cls, "GlobalsDef");
    write_prop(&mut vm.space, globals_def, "HoverWidthPickup", Value::Float(300.0));
    write_prop(&mut vm.space, globals_def, "ItemHoverProjectionHeight", Value::Float(50.0));
    write_prop(&mut vm.space, globals, "TheGlobalsDefinition", Value::Object(Some(globals_def)));
    query.borrow_mut().set_globals(globals);

    let wi = alloc_obj(vm, fx.world_info_cls, "WorldInfo");
    write_prop(&mut vm.space, wi, "NetMode", Value::Byte(0));
    actors.borrow_mut().place_world_info(wi).expect("place WorldInfo");

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let mgr = alloc_obj(vm, fx.inv_mgr_cls, "MayaInvMgr");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let hud_def = alloc_obj(vm, fx.hud_def_cls, "HudDef");
    write_prop(&mut vm.space, hud_def, "PickupRange", Value::Float(400.0));
    let hud = alloc_obj(vm, fx.hud_cls, "MayaHUD");
    write_prop(&mut vm.space, hud, "PlayerOwner", Value::Object(Some(ctrl)));
    write_prop(&mut vm.space, hud, "WPlayerOwner", Value::Object(Some(ctrl)));
    write_prop(&mut vm.space, hud, "HUDDef", Value::Object(Some(hud_def)));
    write_prop(&mut vm.space, hud, "WorldInfo", Value::Object(Some(wi)));
    write_prop(&mut vm.space, hud, "MaxNumPickups", Value::Int(200));

    write_prop(&mut vm.space, pawn, "InvManager", Value::Object(Some(mgr)));
    write_prop(&mut vm.space, ctrl, "Pawn", Value::Object(Some(pawn)));
    write_prop(&mut vm.space, ctrl, "myHUD", Value::Object(Some(hud)));

    let gun_def = alloc_obj(vm, fx.item_def_cls, "PistolDef");
    let def_data_val = Value::Struct(Rc::new(StructValue {
        ty: fx.weap_def_data_ty,
        fields: vec![Value::Object(Some(gun_def)), Value::Object(None)],
    }));
    let aimed_gun = alloc_obj(vm, fx.weapon_cls, "AimedGun");
    let decoy_gun = alloc_obj(vm, fx.weapon_cls, "DecoyGun");
    write_prop(&mut vm.space, aimed_gun, "DefinitionData", def_data_val.clone());
    write_prop(&mut vm.space, decoy_gun, "DefinitionData", def_data_val);

    let aimed = fx.spawn_pickup(vm, "AimedPickup", [150.0, 0.0, 0.0], aimed_gun);
    let decoy = fx.spawn_pickup(vm, "DecoyPickup", [0.0, 45.0, 0.0], decoy_gun);
    let _ = fx.alloc_pickup_default(vm);

    write_prop(
        &mut vm.space,
        globals,
        "PickupList",
        Value::array(vec![Value::Object(Some(decoy)), Value::Object(Some(aimed))]),
    );

    let interact = HostInteract::new(empty_collision());

    // Step 1: Maya touches the closer decoy first (Link 7 fixture).
    interact.touch_pickup(vm, decoy, pawn).expect("touch decoy");
    assert_eq!(read_obj(&vm.space, ctrl, "CurrentTouchedPickupable"), Some(decoy));

    // Step 2: Aim at the gun ahead (+X) and press use (aim_pickup + take_pickup).
    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 20.0], [1.0, 0.0, 0.0]).expect("pose");
    let outcome = interact.use_aimed_pickup(vm, ctrl, pose, false).expect("use aimed pickup");

    assert_eq!(outcome.look.outcome, PickupTargetingOutcome::Hover { winner: aimed, reported: true });
    assert_eq!(outcome.look.seen_pickup, Some(aimed));
    assert_eq!(outcome.look.touched_pickup, Some(decoy));
    assert_eq!(outcome.look.effective_pickup, Some(aimed));

    assert_eq!(
        outcome.take,
        PickupTakeOutcome::Attempted {
            target_pickup: aimed,
            inventory_item: Some(aimed_gun),
            equip_requested: false,
            pickup_destroyed: true,
            item_in_inventory: true,
        }
    );
    // Decoy remains live, enabled, and still holding its own weapon.
    assert!(!ow_world::actors::is_destroyed(&vm.space, decoy).expect("decoy alive"));
    assert_eq!(read_obj(&vm.space, decoy, "Inventory"), Some(decoy_gun));
}

#[test]
fn link7_aim_pickup_preserves_no_hud_layer_absent_and_blocks_wall_occlusion() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let query = world.query();
    let actors = world.actors();
    let vm = &mut world.vm;
    fx.bind_targeting_getters(vm);
    fx.bind_pickup_methods(vm);

    let ctrl = alloc_obj(vm, fx.player_controller_cls, "CtrlNoHud");
    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    write_prop(&mut vm.space, ctrl, "Pawn", Value::Object(Some(pawn)));

    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 20.0], [1.0, 0.0, 0.0]).expect("pose");
    let interact = HostInteract::new(empty_collision());

    // Without myHUD, aim_pickup must preserve the real `NotYet { LayerAbsent }` guard with zero writes.
    let before = Counters::read(vm);
    let err = interact.aim_pickup(vm, ctrl, pose).expect_err("no HUD must refuse");
    assert_eq!(Counters::read(vm), before, "no-HUD refusal must write nothing");
    match err {
        VmError::NotYet(ny) => {
            assert!(matches!(ny.missing, Missing::LayerAbsent(_)), "expected LayerAbsent, got {:?}", ny.missing);
            assert!(!ny.what.starts_with(PARTIAL_WRITES_PREFIX), "pre-write refusal must not carry prefix");
        }
        other => panic!("expected NotYet::LayerAbsent, got {other:?}"),
    }

    // Wire HUD + globals + aimed pickup behind a solid H4 brush wall: targeting must answer NoWinner.
    let globals = alloc_obj(vm, fx.globals_cls, "Globals");
    let globals_def = alloc_obj(vm, fx.globals_def_cls, "GlobalsDef");
    write_prop(&mut vm.space, globals_def, "HoverWidthPickup", Value::Float(300.0));
    write_prop(&mut vm.space, globals_def, "ItemHoverProjectionHeight", Value::Float(50.0));
    write_prop(&mut vm.space, globals, "TheGlobalsDefinition", Value::Object(Some(globals_def)));
    query.borrow_mut().set_globals(globals);

    let wi = alloc_obj(vm, fx.world_info_cls, "WorldInfo");
    actors.borrow_mut().place_world_info(wi).expect("place wi");
    let _ = fx.alloc_pickup_default(vm);

    let hud_def = alloc_obj(vm, fx.hud_def_cls, "HudDef");
    write_prop(&mut vm.space, hud_def, "PickupRange", Value::Float(400.0));
    let hud = alloc_obj(vm, fx.hud_cls, "Hud");
    write_prop(&mut vm.space, hud, "PlayerOwner", Value::Object(Some(ctrl)));
    write_prop(&mut vm.space, hud, "WPlayerOwner", Value::Object(Some(ctrl)));
    write_prop(&mut vm.space, hud, "HUDDef", Value::Object(Some(hud_def)));
    write_prop(&mut vm.space, hud, "WorldInfo", Value::Object(Some(wi)));
    write_prop(&mut vm.space, hud, "MaxNumPickups", Value::Int(200));
    write_prop(&mut vm.space, ctrl, "myHUD", Value::Object(Some(hud)));

    let gun_def = alloc_obj(vm, fx.item_def_cls, "GunDef");
    let gun = alloc_obj(vm, fx.weapon_cls, "Gun");
    write_prop(
        &mut vm.space,
        gun,
        "DefinitionData",
        Value::Struct(Rc::new(StructValue {
            ty: fx.weap_def_data_ty,
            fields: vec![Value::Object(Some(gun_def)), Value::Object(None)],
        })),
    );
    let aimed = fx.spawn_pickup(vm, "OccludedPickup", [150.0, 0.0, 0.0], gun);
    write_prop(&mut vm.space, globals, "PickupList", Value::array(vec![Value::Object(Some(aimed))]));

    let wall_interact = HostInteract::new(collision_with_box([70.0, -50.0, -50.0], [80.0, 50.0, 100.0]));
    let look = wall_interact.aim_pickup(vm, ctrl, pose).expect("wall occluded look");
    assert_eq!(look.outcome, PickupTargetingOutcome::NoWinner { cleared: false });
    assert_eq!(look.seen_pickup, None);
}

// ---------------------------------------------------------------------------------------------------------------
// Link 9 tests: Phaselock target selection, cast state capture, cooldown gating, and drain
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn link9_select_phaselock_target_prefers_aimed_and_respects_h4_occlusion() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let centered = alloc_obj(vm, fx.ai_pawn_cls, "EnemyCentered");
    write_prop(&mut vm.space, centered, "Location", vec_val(fx.vec_ty, 600.0, 0.0, 0.0));

    let off_axis = alloc_obj(vm, fx.ai_pawn_cls, "EnemyOffAxis");
    write_prop(&mut vm.space, off_axis, "Location", vec_val(fx.vec_ty, 400.0, 350.0, 0.0));

    let dead = alloc_obj(vm, fx.ai_pawn_cls, "EnemyDead");
    write_prop(&mut vm.space, dead, "Location", vec_val(fx.vec_ty, 300.0, 0.0, 0.0));
    write_prop(&mut vm.space, dead, "bIsDead", Value::Bool(true));

    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 70.0], [1.0, 0.0, 0.0]).expect("pose");
    let cands = [
        PhaselockCandidate::new(dead, 40.0, 70.0),
        PhaselockCandidate::new(off_axis, 40.0, 70.0),
        PhaselockCandidate::new(centered, 40.0, 70.0),
    ];

    let clear = HostInteract::new(empty_collision());
    let before = Counters::read(vm);
    let pick = clear
        .select_phaselock_target(vm, pose, &cands)
        .expect("select target")
        .expect("centered target chosen");
    assert_eq!(Counters::read(vm), before, "select_phaselock_target must write nothing");
    assert_eq!(pick.pawn, centered);
    assert!(pick.score > 0.0);
    assert!((pick.depth - 600.0).abs() < 1e-3);
    assert!(pick.within_world_space_radius);

    // Block line of sight to `centered` with a brush wall at x = 200..220.
    let blocked = HostInteract::new(collision_with_box([200.0, -50.0, -50.0], [220.0, 50.0, 200.0]));
    assert_eq!(
        blocked.select_phaselock_target(vm, pose, &cands).expect("blocked select"),
        None,
        "occluded centered enemy and off-axis/dead enemies must yield None"
    );
}

#[test]
fn link9_cast_phaselock_lift_captures_target_cooldown_and_drain() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let target = alloc_obj(vm, fx.ai_pawn_cls, "Bullymong");
    let skill = alloc_obj(vm, fx.lift_skill_cls, "PhaselockSkill");
    let pool = alloc_obj(vm, fx.pool_cls, "CooldownPool");

    write_prop(&mut vm.space, ctrl, "Pawn", Value::Object(Some(pawn)));
    write_prop(&mut vm.space, ctrl, "ActionSkillCooldownPool", Value::Object(Some(pool)));
    write_prop(&mut vm.space, pool, "MaxValue", Value::Float(13.0));
    write_prop(&mut vm.space, pool, "MinValue", Value::Float(0.0));
    write_prop(&mut vm.space, pool, "CurrentValue", Value::Float(13.0));
    write_prop(&mut vm.space, pool, "LastMaxValue", Value::Float(13.0));
    write_prop(&mut vm.space, pool, "LastMinValue", Value::Float(0.0));
    write_prop(&mut vm.space, pool, "LastCurrentValue", Value::Float(13.0));
    write_prop(&mut vm.space, pool, "ConsumptionRate", Value::Float(1.0));
    write_prop(&mut vm.space, pool, "bIsAuthoritative", Value::Bool(true));

    let pawn_cls = fx.pawn_cls;
    let ctrl_cls = fx.controller_cls;
    let actor_cls = fx.actor_cls;
    let enum_id = fx.phaselock_state_enum;
    register_method(
        vm,
        fx.lift_skill_cls,
        "WillowGame.LiftActionSkill",
        "OnActionSkillStarted",
        None,
        vec![
            ("InstigatorPawn", PropKind::Object { class: pawn_cls }),
            ("InstigatorController", PropKind::Object { class: ctrl_cls }),
            ("TargetActor", PropKind::Object { class: actor_cls }),
        ],
        None,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let skill = c.this.expect("skill");
            let tgt = match c.arg(2)? {
                Value::Object(o) => *o,
                _ => None,
            };
            let intro_idx = c
                .vm
                .space
                .names
                .find(PHASELOCK_LIFTED_STATE)
                .and_then(|n| c.vm.space.classes.enum_layout(enum_id)?.index_of(n))
                .expect("EPLS_Intro index") as u8;
            write_prop(&mut c.vm.space, skill, "LiftedPawn", Value::Object(tgt));
            write_prop(&mut c.vm.space, skill, "CurrentState", Value::Byte(intro_idx));
            write_prop(&mut c.vm.space, skill, "SkillDuration", Value::Float(5.7));
            Ok(Value::None)
        }),
    );

    let interact = HostInteract::new(empty_collision());
    let req = PhaselockCastRequest::lift(ctrl, pawn, skill, Some(target));

    // While pool CurrentValue == 13.0, cast refuses write-free as OnCooldown.
    let before = Counters::read(vm);
    assert_eq!(
        interact.cast_phaselock(vm, &req).expect("on cooldown"),
        PhaselockCastOutcome::OnCooldown { remaining: 13.0, max: 13.0 }
    );
    assert_eq!(Counters::read(vm), before, "cooldown refusal must write nothing");

    // Drain cooldown via real `ow_skills::action_skill::drain` until ready.
    let drained = interact.drain_phaselock_cooldown(vm, pool, 13.0).expect("drain");
    assert_eq!(drained.after, 0.0);

    // Cast now succeeds and captures `target` in `EPLS_Intro` with duration 5.7 s.
    let cast = interact.cast_phaselock(vm, &req).expect("phaselock cast");
    assert_eq!(
        cast,
        PhaselockCastOutcome::Cast(PhaselockCastState {
            skill: Some(skill),
            active_target: Some(target),
            state_name: Some(PHASELOCK_LIFTED_STATE.to_string()),
            lifted: true,
            duration_seconds: Some(5.7),
            cooldown_remaining: Some(0.0),
            cooldown_max: Some(13.0),
        })
    );
}

#[test]
fn link9_cast_phaselock_via_start_action_skill_route() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let target = alloc_obj(vm, fx.ai_pawn_cls, "Enemy");
    let skill = alloc_obj(vm, fx.lift_skill_cls, "PhaselockSkill");

    let called = Rc::new(RefCell::new(None::<Option<ObjRef>>));
    let called_clone = Rc::clone(&called);
    let actor_cls = fx.actor_cls;
    let enum_id = fx.phaselock_state_enum;
    register_method(
        vm,
        fx.player_controller_cls,
        "WillowGame.WillowPlayerController",
        "ServerStartActionSkill",
        None,
        vec![("TargetActor", PropKind::Object { class: actor_cls })],
        None,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let tgt = match c.arg(0)? {
                Value::Object(o) => *o,
                _ => None,
            };
            *called_clone.borrow_mut() = Some(tgt);
            let intro_idx = c
                .vm
                .space
                .names
                .find(PHASELOCK_LIFTED_STATE)
                .and_then(|n| c.vm.space.classes.enum_layout(enum_id)?.index_of(n))
                .expect("EPLS_Intro") as u8;
            write_prop(&mut c.vm.space, skill, "LiftedPawn", Value::Object(tgt));
            write_prop(&mut c.vm.space, skill, "CurrentState", Value::Byte(intro_idx));
            write_prop(&mut c.vm.space, skill, "SkillDuration", Value::Float(5.0));
            Ok(Value::None)
        }),
    );

    let interact = HostInteract::new(empty_collision());
    let req = PhaselockCastRequest::start_action_skill(ctrl, pawn, Some(skill), Some(target));
    let out = interact.cast_phaselock(vm, &req).expect("start action skill");
    assert_eq!(*called.borrow(), Some(Some(target)));
    match out {
        PhaselockCastOutcome::Cast(state) => {
            assert_eq!(state.active_target, Some(target));
            assert!(state.lifted);
            assert_eq!(state.duration_seconds, Some(5.0));
        }
        other => panic!("expected Cast, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Links 10-12 tests: interactive object selection/use and real MissionSystem accept -> objective -> turn-in
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn links10_12_select_usable_interactive_respects_nearest_wall_skip_trade_and_gate() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let skipped_obj = alloc_obj(vm, fx.interactive_cls, "DeletingProp");
    write_prop(&mut vm.space, skipped_obj, "bDeleteMe", Value::Bool(true));

    let trade_proxy = alloc_obj(vm, fx.interactive_cls, "CoopTradeProxy");

    let near_giver = alloc_obj(vm, fx.interactive_cls, "MarcusGiver");
    let can_use_prop = vm.space.prop(fx.interactive_cls, "bCanBeUsed").expect("bCanBeUsed");
    vm.space
        .write(near_giver, PropAddr { prop: can_use_prop, index: 0 }, Value::Bool(true))
        .expect("set usable");

    let far_chest = alloc_obj(vm, fx.interactive_cls, "FarChest");
    vm.space
        .write(far_chest, PropAddr { prop: can_use_prop, index: 0 }, Value::Bool(true))
        .expect("set usable");

    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 50.0], [1.0, 0.0, 0.0]).expect("pose");
    let targets = [
        InteractiveTarget::cylinder(skipped_obj, [60.0, 0.0, 50.0], 20.0, 50.0),
        InteractiveTarget::cylinder(trade_proxy, [90.0, 0.0, 50.0], 20.0, 50.0).with_trade_proxy(true),
        InteractiveTarget::cylinder(far_chest, [240.0, 0.0, 50.0], 30.0, 50.0),
        InteractiveTarget::cylinder(near_giver, [150.0, 0.0, 50.0], 30.0, 50.0),
    ];

    let clear = HostInteract::new(empty_collision());
    // Gate closed -> nothing chosen.
    assert_eq!(
        clear.select_usable_interactive(vm, pose, &targets, false).expect("gate closed"),
        InteractiveSelection { usable: None, trade_proxy: None, distance: None }
    );

    // Gate open -> skipped ignored, trade proxy remembered, nearest usable (near_giver) chosen over far_chest.
    let sel = clear.select_usable_interactive(vm, pose, &targets, true).expect("gate open");
    assert_eq!(sel.usable, Some(near_giver));
    assert_eq!(sel.trade_proxy, Some(trade_proxy));
    assert!(sel.distance.is_some_and(|d| (d - 120.0).abs() < 1e-3));

    // Put a wall at x = 100..110 in front of near_giver (120 uu) and far_chest (210 uu); trade_proxy at 70..110 hits at 70.
    let walled = HostInteract::new(collision_with_box([100.0, -50.0, 0.0], [110.0, 50.0, 120.0]));
    let blocked = walled.select_usable_interactive(vm, pose, &targets, true).expect("wall blocks");
    assert_eq!(blocked.usable, None, "wall must stop ray before reaching near_giver");
    assert_eq!(blocked.trade_proxy, Some(trade_proxy), "trade proxy in front of wall is still remembered");
}

#[test]
fn links10_12_use_interactive_object_dispatches_use_object() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let giver = alloc_obj(vm, fx.interactive_cls, "MissionBoard");
    let used_log = Rc::new(RefCell::new(Vec::<(ObjRef, u8)>::new()));
    let log_clone = Rc::clone(&used_log);
    let ctrl_cls = fx.controller_cls;
    register_method(
        vm,
        fx.interactive_cls,
        "WillowGame.WillowInteractiveObject",
        "UseObject",
        None,
        vec![
            ("User", PropKind::Object { class: ctrl_cls }),
            ("UseType", PropKind::Byte { enum_: None }),
        ],
        Some(PropKind::Bool),
        Rc::new(move |c: &mut NativeCall<'_>| {
            let user = match c.arg(0)? {
                Value::Object(Some(u)) => *u,
                _ => return Ok(Value::Bool(false)),
            };
            let ty = match c.arg(1)? {
                Value::Byte(b) => *b,
                _ => 0,
            };
            log_clone.borrow_mut().push((user, ty));
            Ok(Value::Bool(true))
        }),
    );

    let interact = HostInteract::new(empty_collision());
    let outcome = interact
        .use_interactive_object(vm, ctrl, giver, UT_PRIMARY)
        .expect("use interactive");
    assert_eq!(outcome, InteractiveUseOutcome { target: giver, use_type: UT_PRIMARY, used: true });
    assert_eq!(*used_log.borrow(), vec![(ctrl, UT_PRIMARY)]);
}

/// Builds a minimal synthetic `.upk` install with one mission (`ToyMission`) having one objective set (`SetA`,
/// `bCanCompleteMission = true`) and one objective (`ObjIgnite`, count 1), using `ow_package::testkit` only.
fn build_synthetic_mission_install() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-interact-mission-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let object_import = |p: &mut PackageBuilder| -> i32 {
        let core = p.add_import("Core", "Package", 0, "Core");
        p.add_import("Core", "Class", core, "Object")
    };

    // Core.upk
    {
        let mut d = Declarations::new(&[]);
        let object = d.cls("Object", 0);
        d.cls("Package", object);
        std::fs::write(dir.join("Core.upk"), d.build()).expect("write Core.upk");
    }
    // Engine.upk
    {
        let mut d = Declarations::new(&[]);
        let object = object_import(&mut d.p);
        let targetable = d.cls("ITargetable", object);
        d.enum_(targetable, "EChangeStatus", &["CHANGE_Toggle", "CHANGE_Enable", "CHANGE_Disable"]);
        std::fs::write(dir.join("Engine.upk"), d.build()).expect("write Engine.upk");
    }
    // GearboxFramework.upk
    {
        let mut d = Declarations::new(&["Int", "Float", "Bool", "Name", "Object", "Array", "Struct", "Byte"]);
        let object = object_import(&mut d.p);
        let bpd = d.cls("BehaviorProviderDefinition", object);
        let var_types = d.enum_(bpd, "EBehaviorVariableType", &["BVAR_None", "BVAR_Object", "BVAR_Int"]);
        let link_types = d.enum_(bpd, "EBehaviorVariableLinkType", &["BVARLINK_Unknown", "BVARLINK_Input", "BVARLINK_Output"]);
        let sub = d.struct_("SubarrayData", None);
        d.prop("Int", sub, "ArrayIndexAndLength", 0);
        let defaults = {
            let mut t = d.p.bool_tag("bEnabled", true);
            t.extend_from_slice(&d.none);
            t
        };
        let user = d.struct_("BehaviorEventUserData", Some(&defaults));
        d.prop("Name", user, "EventName", 0);
        d.prop("Bool", user, "bEnabled", 0);
        d.prop("Int", user, "MaxTriggerCount", 0);
        d.prop("Float", user, "ReTriggerDelay", 0);
        let event = d.struct_("BehaviorEventData2", None);
        d.prop("Struct", event, "UserData", user);
        d.prop("Struct", event, "OutputVariables", sub);
        d.prop("Struct", event, "OutputLinks", sub);
        let data = d.struct_("BehaviorData2", None);
        d.prop("Object", data, "Behavior", object);
        d.prop("Struct", data, "LinkedVariables", sub);
        d.prop("Struct", data, "OutputLinks", sub);
        let link = d.struct_("BehaviorOutputLinkData", None);
        d.prop("Int", link, "LinkIdAndLinkedBehavior", 0);
        d.prop("Float", link, "ActivateDelay", 0);
        let var = d.struct_("BehaviorVariableData", None);
        d.prop("Name", var, "Name", 0);
        d.prop("Byte", var, "Type", var_types);
        let vlink = d.struct_("BehaviorVariableLinkData2", None);
        d.prop("Name", vlink, "PropertyName", 0);
        d.prop("Byte", vlink, "VariableLinkType", link_types);
        d.prop("Byte", vlink, "ConnectionIndex", 0);
        d.prop("Struct", vlink, "LinkedVariables", sub);
        let seq = d.struct_("BehaviorSequenceData", None);
        d.prop("Name", seq, "BehaviorSequenceName", 0);
        d.prop("Bool", seq, "bEnabledOnSpawn", 0);
        d.prop("Bool", seq, "bSequenceEnabledMutex", 0);
        d.prop("Object", seq, "CustomEnableCondition", object);
        d.array_of(seq, "EventData2", "Struct", event);
        d.array_of(seq, "BehaviorData2", "Struct", data);
        d.array_of(seq, "VariableData", "Struct", var);
        d.array_of(seq, "ConsolidatedOutputLinkData", "Struct", link);
        d.array_of(seq, "ConsolidatedVariableLinkData", "Struct", vlink);
        d.array_of(seq, "ConsolidatedLinkedVariables", "Int", 0);
        d.array_of(bpd, "BehaviorSequences", "Struct", seq);
        let path = d.struct_("NameBasedObjectPath", None);
        let mut slots = PropSpec::new("Name", path, "PathComponentNames");
        slots.dim = 3;
        d.prop_with(&slots);
        let change = d.cls("Behavior_ChangeRemoteBehaviorSequenceState", object);
        d.prop("Struct", change, "ProviderDefinitionPathName", path);
        d.prop("Name", change, "SequenceName", 0);
        d.prop("Byte", change, "Action", 0);
        d.cls("Behavior_TriggerDialogEvent", object);
        std::fs::write(dir.join("GearboxFramework.upk"), d.build()).expect("write GearboxFramework.upk");
    }
    // WillowGame.upk
    {
        let mut d = Declarations::new(&["Float", "Object", "Struct", "Bool", "Array", "Int", "Name", "Str", "Byte"]);
        let object = object_import(&mut d.p);
        let mission = d.cls("MissionDefinition", object);
        d.array_of(mission, "ObjectiveSetDefs", "Object", object);
        d.array_of(mission, "ObjectiveDefs", "Object", object);
        d.prop("Object", mission, "InitialObjectiveSet", object);
        d.prop("Object", mission, "BehaviorProvider", object);
        d.prop("Bool", mission, "bActivateInitialObjectiveSet", 0);
        d.prop("Str", mission, "MissionName", 0);
        d.prop("Object", mission, "MissionWeapon", object);
        d.prop("Object", mission, "GameStageRegion", object);
        d.array_of(mission, "Dependencies", "Object", object);
        d.prop("Bool", mission, "bPlotCritical", 0);
        d.prop("Bool", mission, "bRepeatable", 0);
        let dependency = d.struct_("ObjectiveDependencyData", None);
        d.prop("Object", dependency, "Objective", object);
        d.prop("Byte", dependency, "Status", 0);
        d.prop("Struct", mission, "ObjectiveDependency", dependency);
        let set = d.cls("MissionObjectiveSetDefinition", object);
        d.array_of(set, "ObjectiveDefinitions", "Object", object);
        d.prop("Object", set, "NextSet", object);
        d.prop("Bool", set, "bCanCompleteMission", 0);
        d.prop("Bool", set, "bAutoEnableNextSet", 0);
        let objective = d.cls("MissionObjectiveDefinition", object);
        d.prop("Int", objective, "ObjectiveCount", 0);
        d.prop("Bool", objective, "bRememberItemsWithinObjective", 0);
        d.prop("Bool", objective, "bObjectiveIsOptional", 0);
        d.prop("Str", objective, "ProgressMessage", 0);
        d.prop("Name", objective, "StatId", 0);
        std::fs::write(dir.join("WillowGame.upk"), d.build()).expect("write WillowGame.upk");
    }
    // Synthetic mission package `ToyInteractMission.upk`
    {
        let mut p = PackageBuilder::new_empty();
        let wg = p.add_import("Core", "Package", 0, "WillowGame");
        let mission_cls = p.add_import("Core", "Class", wg, "MissionDefinition");
        let set_cls = p.add_import("Core", "Class", wg, "MissionObjectiveSetDefinition");
        let obj_cls = p.add_import("Core", "Class", wg, "MissionObjectiveDefinition");

        let obj_data = {
            let mut b = vec![0u8; 4]; // Object prefix
            b.extend_from_slice(&p.int_tag("ObjectiveCount", 1));
            b.extend_from_slice(&p.none());
            b
        };
        let obj_exp = p.add_export(obj_cls, "ObjIgnite", obj_data);

        let set_data = {
            let mut b = vec![0u8; 4];
            b.extend_from_slice(&p.array_tag("ObjectiveDefinitions", 1, &obj_exp.to_le_bytes()));
            b.extend_from_slice(&p.bool_tag("bCanCompleteMission", true));
            b.extend_from_slice(&p.none());
            b
        };
        let set_exp = p.add_export(set_cls, "SetA", set_data);

        let mission_data = {
            let mut b = vec![0u8; 4];
            b.extend_from_slice(&p.array_tag("ObjectiveSetDefs", 1, &set_exp.to_le_bytes()));
            b.extend_from_slice(&p.array_tag("ObjectiveDefs", 1, &obj_exp.to_le_bytes()));
            b.extend_from_slice(&p.object_tag("InitialObjectiveSet", set_exp));
            b.extend_from_slice(&p.bool_tag("bActivateInitialObjectiveSet", true));
            b.extend_from_slice(&p.none());
            b
        };
        p.add_export(mission_cls, "ToyMission", mission_data);
        std::fs::write(dir.join("ToyInteractMission.upk"), p.build()).expect("write ToyInteractMission.upk");
    }

    dir
}

#[test]
fn links10_12_mission_tracker_accept_advance_turn_in_and_tick() {
    let dir = build_synthetic_mission_install();
    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).expect("open defs");
    let attrs = Rc::new(AttributeSystem::standard().expect("attrs"));
    let mut vm = Vm::new(ObjectSpace::new(), defs, attrs, ParityMode::Off);
    let pkg = PackageName::parse("ToyInteractMission").expect("pkg name");
    let mission = MissionSystem::new(&mut vm, &pkg, "ToyMission").expect("MissionSystem::new");

    let interact = HostInteract::new(empty_collision());
    let completed = DetSet::new();

    // Link 10: accept mission (NotStarted -> Active, SetA active).
    let acc = interact.accept_mission(&mut vm, &mission, &completed).expect("accept");
    assert!(acc.changed);
    assert_eq!(acc.status, Status::Active);
    assert_eq!(acc.active_set, "SetA");

    // Link 11: advance objective (ObjIgnite 0 -> 1 -> SetA complete -> ReadyToTurnIn).
    let adv = interact
        .advance_mission_objective(&mut vm, &mission, "ObjIgnite", 0)
        .expect("advance objective");
    assert!(adv.changed);
    assert_eq!(adv.status, Status::ReadyToTurnIn);

    // Tick mission cleanly with positive dt; reject NaN/negative dt write-free.
    let ticked = interact.tick_mission(&mut vm, &mission, 0.5).expect("tick");
    assert!(ticked.changed);
    assert!(interact.tick_mission(&mut vm, &mission, -0.1).is_err());
    assert!(interact.tick_mission(&mut vm, &mission, f64::NAN).is_err());

    // Link 12: turn in mission (ReadyToTurnIn -> Complete).
    let turn_in = interact.turn_in_mission(&mut vm, &mission).expect("turn in");
    assert!(turn_in.changed);
    assert_eq!(turn_in.status, Status::Complete);

    // Turning in again is a clean no-op (can_end() == false).
    let again = interact.turn_in_mission(&mut vm, &mission).expect("turn in again");
    assert!(!again.changed);
    assert_eq!(again.status, Status::Complete);

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Write-free/load-free preflight, strict scalar/finite validation, and partial-write tagging
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn preflight_refuses_bad_inputs_scalars_and_unloaded_handles_write_free() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    // AimPose / builder input validation.
    assert!(AimPose::new([f64::NAN, 0.0, 0.0], Rotator::new(0, 0, 0)).is_err());
    assert!(AimPose::from_eye_and_direction([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]).is_err());
    assert!(AimPose::from_eye_and_direction([0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0]).is_err());
    assert!(HostInteract::new(empty_collision()).with_pickup_range(0.0).is_err());
    assert!(HostInteract::new(empty_collision()).with_pickup_range(f32::NAN).is_err());
    assert!(HostInteract::new(empty_collision()).with_vertical_fov_deg(180.0).is_err());
    assert!(HostInteract::new(empty_collision()).with_interaction_distance(-5.0).is_err());

    // Non-finite Location on a pickup must be refused write-free.
    let gun = alloc_obj(vm, fx.weapon_cls, "Gun");
    let bad_loc_pickup = fx.spawn_pickup(vm, "BadLocPickup", [f32::NAN, 0.0, 0.0], gun);
    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]).expect("pose");
    let interact = HostInteract::new(empty_collision());
    let before = Counters::read(vm);
    let err = interact
        .select_aimed_pickup(vm, pose, &[bad_loc_pickup])
        .expect_err("NaN location refused");
    assert_eq!(Counters::read(vm), before, "bad scalar refusal must write nothing");
    assert!(matches!(err, VmError::Script { .. }));

    // Static-array scalar violation (`array_dim == 2` on `bIsDead`) on a Phaselock candidate must fail write-free.
    let bad_pawn_props = vec![pdecl_dim(&mut vm.space, "bIsDead", PropKind::Bool, 2)];
    let bad_pawn_cls = vm
        .space
        .classes
        .define("WillowGame.BadArrayPawn", Some(fx.actor_cls), bad_pawn_props)
        .expect("BadArrayPawn");
    let bad_pawn_subclass_props = vec![pdecl_dim(&mut vm.space, "bIsDead", PropKind::Bool, 2)];
    let _ = bad_pawn_cls;
    let bad_sub_pawn_cls = vm
        .space
        .classes
        .define("WillowGame.BadPawnSub", Some(fx.pawn_cls), bad_pawn_subclass_props)
        .expect("BadPawnSub");
    let bad_enemy = alloc_obj(vm, bad_sub_pawn_cls, "BadEnemy");
    write_prop(&mut vm.space, bad_enemy, "Location", vec_val(fx.vec_ty, 400.0, 0.0, 0.0));
    let before = Counters::read(vm);
    let err = interact
        .select_phaselock_target(vm, pose, &[PhaselockCandidate::new(bad_enemy, 40.0, 0.0)])
        .expect_err("array_dim != 1 must be refused");
    assert_eq!(Counters::read(vm), before);
    assert!(matches!(err, VmError::Script { .. }));

    // Slotless stand-in object (non-resident) must refuse write-free with NotYet { NotRead } and NO partial-writes prefix.
    let ghost = vm
        .space
        .alloc_stand_in(fx.pickup_cls, "GhostPickup", Origin::Resource { package: 0, index: 1 })
        .expect("alloc stand-in");
    let before = Counters::read(vm);
    let err = interact
        .select_aimed_pickup(vm, pose, &[ghost])
        .expect_err("slotless handle refused");
    assert_eq!(Counters::read(vm), before);
    match err {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(!ny.what.starts_with(PARTIAL_WRITES_PREFIX));
        }
        other => panic!("expected NotYet::NotRead for slotless handle, got {other:?}"),
    }

    // Wrong state on touch_pickup refuses write-free.
    let ok_pickup = fx.spawn_pickup(vm, "IdlePickup", [100.0, 0.0, 0.0], gun);
    vm.space.heap.get_mut(ok_pickup).expect("live").state = None;
    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let before = Counters::read(vm);
    assert!(interact.touch_pickup(vm, ok_pickup, pawn).is_err());
    assert_eq!(Counters::read(vm), before);

    // Invalid use_type on use_interactive_object refuses write-free.
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "Ctrl");
    let giver = alloc_obj(vm, fx.interactive_cls, "Giver");
    let before = Counters::read(vm);
    assert!(interact.use_interactive_object(vm, ctrl, giver, 99).is_err());
    assert_eq!(Counters::read(vm), before);
}

#[test]
fn partial_write_not_yet_tagged_only_after_actual_write() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let target = alloc_obj(vm, fx.ai_pawn_cls, "Enemy");
    let skill = alloc_obj(vm, fx.lift_skill_cls, "PartialSkill");

    let pawn_cls = fx.pawn_cls;
    let ctrl_cls = fx.controller_cls;
    let actor_cls = fx.actor_cls;
    register_method(
        vm,
        fx.lift_skill_cls,
        "WillowGame.LiftActionSkill",
        "OnActionSkillStarted",
        None,
        vec![
            ("InstigatorPawn", PropKind::Object { class: pawn_cls }),
            ("InstigatorController", PropKind::Object { class: ctrl_cls }),
            ("TargetActor", PropKind::Object { class: actor_cls }),
        ],
        None,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let s = c.this.expect("skill");
            let tgt = match c.arg(2)? {
                Value::Object(o) => *o,
                _ => None,
            };
            // Commit an actual heap write first, then hit a NotYet guard.
            write_prop(&mut c.vm.space, s, "LiftedPawn", Value::Object(tgt));
            Err(NotYet::not_read("unread follow-up rule inside cast", RECORD).into())
        }),
    );

    let interact = HostInteract::new(empty_collision());
    let req = PhaselockCastRequest::lift(ctrl, pawn, skill, Some(target));
    let err = interact.cast_phaselock(vm, &req).expect_err("mid-cast NotYet");
    match err {
        VmError::NotYet(ny) => {
            assert!(
                ny.what.starts_with(PARTIAL_WRITES_PREFIX),
                "expected partial-writes prefix after heap write, got: {}",
                ny.what
            );
            assert_eq!(ny.missing, Missing::NotRead);
        }
        other => panic!("expected tagged NotYet, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// ParityMode::Reference invariance across every VM-facing entry point
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn parity_reference_refuses_every_entry_point_write_free() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Reference);
    let vm = &mut world.vm;

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let target = alloc_obj(vm, fx.ai_pawn_cls, "Enemy");
    let gun = alloc_obj(vm, fx.weapon_cls, "Gun");
    let pickup = fx.spawn_pickup(vm, "Pickup", [150.0, 0.0, 0.0], gun);
    let skill = alloc_obj(vm, fx.lift_skill_cls, "Skill");
    let pool = alloc_obj(vm, fx.pool_cls, "Pool");
    let giver = alloc_obj(vm, fx.interactive_cls, "Giver");

    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 20.0], [1.0, 0.0, 0.0]).expect("pose");
    let interact = HostInteract::new(empty_collision());
    let before = Counters::read(vm);

    let assert_ref_not_yet = |res: Result<(), VmError>, label: &str| match res {
        Err(VmError::NotYet(ny)) => {
            assert_eq!(ny.missing, Missing::NotRead, "{label}: expected NotRead");
            assert!(
                !ny.what.starts_with(PARTIAL_WRITES_PREFIX),
                "{label}: Reference refusal must be write-free and unprefixed"
            );
        }
        other => panic!("{label}: expected NotYet::NotRead under Reference, got {other:?}"),
    };

    assert_ref_not_yet(interact.select_aimed_pickup(vm, pose, &[pickup]).map(|_| ()), "select_aimed_pickup");
    assert_ref_not_yet(interact.aim_pickup(vm, ctrl, pose).map(|_| ()), "aim_pickup");
    assert_ref_not_yet(interact.touch_pickup(vm, pickup, pawn), "touch_pickup");
    assert_ref_not_yet(interact.take_pickup(vm, ctrl, false).map(|_| ()), "take_pickup");
    assert_ref_not_yet(interact.use_aimed_pickup(vm, ctrl, pose, false).map(|_| ()), "use_aimed_pickup");
    assert_ref_not_yet(interact.equip_weapon_effects(vm, gun).map(|_| ()), "equip_weapon_effects");
    assert_ref_not_yet(
        interact
            .select_phaselock_target(vm, pose, &[PhaselockCandidate::new(target, 40.0, 70.0)])
            .map(|_| ()),
        "select_phaselock_target",
    );
    assert_ref_not_yet(
        interact
            .cast_phaselock(vm, &PhaselockCastRequest::lift(ctrl, pawn, skill, Some(target)))
            .map(|_| ()),
        "cast_phaselock",
    );
    assert_ref_not_yet(interact.drain_phaselock_cooldown(vm, pool, 1.0).map(|_| ()), "drain_phaselock_cooldown");
    assert_ref_not_yet(
        interact
            .select_usable_interactive(
                vm,
                pose,
                &[InteractiveTarget::cylinder(giver, [100.0, 0.0, 20.0], 20.0, 50.0)],
                true,
            )
            .map(|_| ()),
        "select_usable_interactive",
    );
    assert_ref_not_yet(
        interact.use_interactive_object(vm, ctrl, giver, UT_PRIMARY).map(|_| ()),
        "use_interactive_object",
    );
    assert_ref_not_yet(
        interact.query_interactive_cost(vm, giver, UT_PRIMARY).map(|_| ()),
        "query_interactive_cost",
    );
    assert_eq!(Counters::read(vm), before, "Reference refusals must perform zero writes/draws/loads");

    // MissionSystem helpers under ParityMode::Reference must also refuse write-free.
    let dir = build_synthetic_mission_install();
    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Reference).expect("open defs");
    let attrs = Rc::new(AttributeSystem::standard().expect("attrs"));
    let mut ref_vm = Vm::new(ObjectSpace::new(), defs, attrs, ParityMode::Reference);
    let pkg = PackageName::parse("ToyInteractMission").expect("pkg");
    let mission = MissionSystem::new(&mut ref_vm, &pkg, "ToyMission").expect("MissionSystem");
    let completed = DetSet::new();
    let m_before = Counters::read(&ref_vm);

    for (label, res) in [
        ("accept_mission", interact.accept_mission(&mut ref_vm, &mission, &completed).map(|_| ())),
        (
            "advance_mission_objective",
            interact.advance_mission_objective(&mut ref_vm, &mission, "ObjIgnite", 0).map(|_| ()),
        ),
        ("turn_in_mission", interact.turn_in_mission(&mut ref_vm, &mission).map(|_| ())),
        ("tick_mission", interact.tick_mission(&mut ref_vm, &mission, 0.5).map(|_| ())),
    ] {
        match res {
            Err(MissionError::Vm(VmError::NotYet(ny))) => {
                assert_eq!(ny.missing, Missing::NotRead, "{label}: expected NotRead");
                assert!(!ny.what.starts_with(PARTIAL_WRITES_PREFIX));
            }
            other => panic!("{label}: expected NotYet::NotRead under Reference, got {other:?}"),
        }
    }
    assert_eq!(Counters::read(&ref_vm), m_before, "MissionSystem Reference refusals must be write-free");
    assert_eq!(mission.status(), Status::NotStarted);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn link6_equip_weapon_effects_refuses_wrong_class_write_free() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let not_a_weapon = alloc_obj(vm, fx.player_pawn_cls, "NotAWeapon");
    let interact = HostInteract::new(empty_collision());
    let before = Counters::read(vm);
    let err = interact
        .equip_weapon_effects(vm, not_a_weapon)
        .expect_err("non-weapon must be refused");
    assert_eq!(Counters::read(vm), before, "wrong-class equip refusal must write nothing");
    assert!(matches!(err, VmError::Script { .. }));
}

#[test]
fn link7_use_aimed_pickup_tags_partial_writes_when_take_refuses_after_hud_writes() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let query = world.query();
    let actors = world.actors();
    let vm = &mut world.vm;
    fx.bind_targeting_getters(vm);

    // Register SawPickupable only, and a PickupSomething that returns NotYet after HUD targeting already wrote.
    let pickup_cls = fx.pickup_cls;
    let ctrl_cls = fx.player_controller_cls;
    register_method(
        vm,
        ctrl_cls,
        "WillowGame.WillowPlayerController",
        "SawPickupable",
        None,
        vec![("Pickup", PropKind::Object { class: pickup_cls })],
        None,
        Rc::new(|c: &mut NativeCall<'_>| {
            let this = c.this.expect("controller");
            let pickup = match c.arg(0)? {
                Value::Object(o) | Value::Interface(o) => *o,
                _ => None,
            };
            write_prop(&mut c.vm.space, this, "CurrentSeenPickupable", Value::Object(pickup));
            Ok(Value::None)
        }),
    );
    register_method(
        vm,
        ctrl_cls,
        "WillowGame.WillowPlayerController",
        "PickupSomething",
        None,
        vec![("bEquip", PropKind::Bool)],
        None,
        Rc::new(|_c: &mut NativeCall<'_>| {
            Err(NotYet::not_read("unread follow-up inside PickupSomething", RECORD).into())
        }),
    );

    let globals = alloc_obj(vm, fx.globals_cls, "Globals");
    let globals_def = alloc_obj(vm, fx.globals_def_cls, "GlobalsDef");
    write_prop(&mut vm.space, globals_def, "HoverWidthPickup", Value::Float(300.0));
    write_prop(&mut vm.space, globals_def, "ItemHoverProjectionHeight", Value::Float(50.0));
    write_prop(&mut vm.space, globals, "TheGlobalsDefinition", Value::Object(Some(globals_def)));
    query.borrow_mut().set_globals(globals);

    let wi = alloc_obj(vm, fx.world_info_cls, "WorldInfo");
    actors.borrow_mut().place_world_info(wi).expect("place wi");
    let _ = fx.alloc_pickup_default(vm);

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let hud_def = alloc_obj(vm, fx.hud_def_cls, "HudDef");
    write_prop(&mut vm.space, hud_def, "PickupRange", Value::Float(400.0));
    let hud = alloc_obj(vm, fx.hud_cls, "Hud");
    write_prop(&mut vm.space, hud, "PlayerOwner", Value::Object(Some(ctrl)));
    write_prop(&mut vm.space, hud, "WPlayerOwner", Value::Object(Some(ctrl)));
    write_prop(&mut vm.space, hud, "HUDDef", Value::Object(Some(hud_def)));
    write_prop(&mut vm.space, hud, "WorldInfo", Value::Object(Some(wi)));
    write_prop(&mut vm.space, hud, "MaxNumPickups", Value::Int(200));
    write_prop(&mut vm.space, ctrl, "Pawn", Value::Object(Some(pawn)));
    write_prop(&mut vm.space, ctrl, "myHUD", Value::Object(Some(hud)));

    let gun_def = alloc_obj(vm, fx.item_def_cls, "GunDef");
    let gun = alloc_obj(vm, fx.weapon_cls, "Gun");
    write_prop(
        &mut vm.space,
        gun,
        "DefinitionData",
        Value::Struct(Rc::new(StructValue {
            ty: fx.weap_def_data_ty,
            fields: vec![Value::Object(Some(gun_def)), Value::Object(None)],
        })),
    );
    let aimed = fx.spawn_pickup(vm, "AimedPickup", [150.0, 0.0, 0.0], gun);
    write_prop(&mut vm.space, globals, "PickupList", Value::array(vec![Value::Object(Some(aimed))]));

    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 20.0], [1.0, 0.0, 0.0]).expect("pose");
    let interact = HostInteract::new(empty_collision());
    let err = interact
        .use_aimed_pickup(vm, ctrl, pose, false)
        .expect_err("PickupSomething NotYet after HUD writes");
    match err {
        VmError::NotYet(ny) => {
            assert!(
                ny.what.starts_with(PARTIAL_WRITES_PREFIX),
                "expected partial-writes prefix after aim_pickup wrote HUD fields, got: {}",
                ny.what
            );
        }
        other => panic!("expected tagged NotYet, got {other:?}"),
    }
}

#[test]
fn preflight_refuses_non_finite_cooldown_and_mistyped_interactive_usable_write_free() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let pawn = alloc_obj(vm, fx.player_pawn_cls, "Maya");
    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let skill = alloc_obj(vm, fx.lift_skill_cls, "Skill");
    let pool = alloc_obj(vm, fx.pool_cls, "BadPool");
    write_prop(&mut vm.space, pool, "CurrentValue", Value::Float(f32::NAN));
    write_prop(&mut vm.space, pool, "MaxValue", Value::Float(13.0));

    let interact = HostInteract::new(empty_collision());
    let req = PhaselockCastRequest::lift(ctrl, pawn, skill, None).with_cooldown_pool(pool);
    let before = Counters::read(vm);
    let err = interact.cast_phaselock(vm, &req).expect_err("NaN cooldown refused");
    assert_eq!(Counters::read(vm), before);
    assert!(matches!(err, VmError::Script { .. }));

    // Interactive actor declaring bCanBeUsed as Int instead of Bool must be rejected strictly.
    let bad_props = vec![pdecl(&mut vm.space, "bCanBeUsed", PropKind::Int)];
    let bad_cls = vm
        .space
        .classes
        .define("WillowGame.BadInteractive", Some(fx.actor_cls), bad_props)
        .expect("BadInteractive");
    let bad_obj = alloc_obj(vm, bad_cls, "BadObj");
    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 50.0], [1.0, 0.0, 0.0]).expect("pose");
    let before = Counters::read(vm);
    let err = interact
        .select_usable_interactive(
            vm,
            pose,
            &[InteractiveTarget::cylinder(bad_obj, [100.0, 0.0, 50.0], 20.0, 50.0)],
            true,
        )
        .expect_err("non-bool bCanBeUsed refused");
    assert_eq!(Counters::read(vm), before);
    assert!(matches!(err, VmError::Script { .. }));
}

#[test]
fn links10_12_use_interactive_object_three_param_iusable_signature_with_pawn_and_both_use_types() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let ctrl = alloc_obj(vm, fx.player_controller_cls, "MayaCtrl");
    let pawn = alloc_obj(vm, fx.player_pawn_cls, "MayaPawn");
    let giver = alloc_obj(vm, fx.ai_pawn_cls, "MarcusNpc");
    let comp_cls = vm
        .space
        .classes
        .define("Engine.PrimitiveComponent", None, vec![])
        .expect("PrimitiveComponent");

    let calls = Rc::new(RefCell::new(Vec::<(Option<ObjRef>, Option<ObjRef>, u8)>::new()));
    let calls_clone = Rc::clone(&calls);
    let pawn_cls = fx.pawn_cls;
    register_method(
        vm,
        fx.ai_pawn_cls,
        "WillowGame.WillowAIPawn",
        "UseObject",
        None,
        vec![
            ("User", PropKind::Object { class: pawn_cls }),
            ("UsedComponent", PropKind::Object { class: comp_cls }),
            ("UsedType", PropKind::Byte { enum_: None }),
        ],
        Some(PropKind::Bool),
        Rc::new(move |c: &mut NativeCall<'_>| {
            let user = match c.arg(0)? {
                Value::Object(o) => *o,
                _ => None,
            };
            let comp = match c.arg(1)? {
                Value::Object(o) => *o,
                _ => None,
            };
            let ty = match c.arg(2)? {
                Value::Byte(b) => *b,
                _ => 255,
            };
            calls_clone.borrow_mut().push((user, comp, ty));
            Ok(Value::Bool(ty == UT_PRIMARY))
        }),
    );

    let interact = HostInteract::new(empty_collision());

    // Without controller.Pawn set, 3-parameter UseObject(Pawn, ...) must refuse write-free.
    let before = Counters::read(vm);
    let err = interact
        .use_interactive_object(vm, ctrl, giver, UT_PRIMARY)
        .expect_err("missing controller.Pawn must refuse");
    assert_eq!(Counters::read(vm), before, "missing Pawn refusal must write nothing");
    assert!(matches!(err, VmError::Script { .. }));
    assert!(calls.borrow().is_empty());

    // Attach Pawn and exercise both UT_PRIMARY and UT_SECONDARY.
    write_prop(&mut vm.space, ctrl, "Pawn", Value::Object(Some(pawn)));
    let primary = interact
        .use_interactive_object(vm, ctrl, giver, UT_PRIMARY)
        .expect("primary UseObject");
    assert_eq!(primary, InteractiveUseOutcome { target: giver, use_type: UT_PRIMARY, used: true });

    let secondary = interact
        .use_interactive_object(vm, ctrl, giver, UT_SECONDARY)
        .expect("secondary UseObject");
    assert_eq!(secondary, InteractiveUseOutcome { target: giver, use_type: UT_SECONDARY, used: false });

    assert_eq!(
        *calls.borrow(),
        vec![(Some(pawn), None, UT_PRIMARY), (Some(pawn), None, UT_SECONDARY)]
    );
}

#[test]
fn links10_12_select_usable_interactive_accepts_two_element_busable_npc_array() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    // WillowAIPawn-style NPC declaring 2-element static array `bUsable[EUsabilityType]`.
    let npc_props = vec![pdecl_dim(&mut vm.space, "bUsable", PropKind::Bool, 2)];
    let npc_cls = vm
        .space
        .classes
        .define("WillowGame.UsableAiNpc", Some(fx.ai_pawn_cls), npc_props)
        .expect("UsableAiNpc");
    let npc = alloc_obj(vm, npc_cls, "MarcusNpc");
    let usable_prop = vm.space.prop(npc_cls, "bUsable").expect("bUsable");

    let pose = AimPose::from_eye_and_direction([0.0, 0.0, 50.0], [1.0, 0.0, 0.0]).expect("pose");
    let interact = HostInteract::new(empty_collision());
    let targets = [InteractiveTarget::cylinder(npc, [150.0, 0.0, 50.0], 30.0, 50.0)];

    // Only secondary usable (bUsable[0] = false, bUsable[1] = true): primary selection must ignore it.
    vm.space
        .write(npc, PropAddr { prop: usable_prop, index: 0 }, Value::Bool(false))
        .expect("set primary false");
    vm.space
        .write(npc, PropAddr { prop: usable_prop, index: 1 }, Value::Bool(true))
        .expect("set secondary true");
    let before = Counters::read(vm);
    let sel = interact
        .select_usable_interactive(vm, pose, &targets, true)
        .expect("secondary-only NPC");
    assert_eq!(Counters::read(vm), before);
    assert_eq!(sel.usable, None);

    // Primary usable (bUsable[0] = true): NPC is selected cleanly.
    vm.space
        .write(npc, PropAddr { prop: usable_prop, index: 0 }, Value::Bool(true))
        .expect("set primary true");
    let sel = interact
        .select_usable_interactive(vm, pose, &targets, true)
        .expect("primary-usable NPC");
    assert_eq!(sel.usable, Some(npc));

    // Malformed 3-element `bUsable[3]` must still be rejected strictly write-free.
    let bad_props = vec![pdecl_dim(&mut vm.space, "bUsable", PropKind::Bool, 3)];
    let bad_cls = vm
        .space
        .classes
        .define("WillowGame.BadUsableNpc", Some(fx.ai_pawn_cls), bad_props)
        .expect("BadUsableNpc");
    let bad_npc = alloc_obj(vm, bad_cls, "BadNpc");
    let before = Counters::read(vm);
    let err = interact
        .select_usable_interactive(
            vm,
            pose,
            &[InteractiveTarget::cylinder(bad_npc, [150.0, 0.0, 50.0], 30.0, 50.0)],
            true,
        )
        .expect_err("bUsable[3] must be rejected");
    assert_eq!(Counters::read(vm), before);
    assert!(matches!(err, VmError::Script { .. }));
}

#[test]
fn link7_select_aimed_pickup_respects_eye_height_75_globals_dimensions_and_flag_offset() {
    let (mut world, fx) = InteractFixture::make_world(ParityMode::Off);
    let vm = &mut world.vm;

    let def_aimed = alloc_obj(vm, fx.item_def_cls, "WT_Aimed");
    write_prop(&mut vm.space, def_aimed, "PickupFlagOffset", vec_val(fx.vec_ty, 0.0, 0.0, 0.0));
    let def_decoy = alloc_obj(vm, fx.item_def_cls, "WT_Decoy");
    write_prop(&mut vm.space, def_decoy, "PickupFlagOffset", vec_val(fx.vec_ty, 0.0, 0.0, 0.0));

    let make_weap = |vm: &mut Vm, name: &str, def: ObjRef| -> ObjRef {
        let w = alloc_obj(vm, fx.weapon_cls, name);
        let data = Value::Struct(Rc::new(StructValue {
            ty: fx.weap_def_data_ty,
            fields: vec![Value::Object(Some(def)), Value::Object(None)],
        }));
        write_prop(&mut vm.space, w, "DefinitionData", data);
        w
    };
    let aimed_weap = make_weap(vm, "AimedGun", def_aimed);
    let decoy_weap = make_weap(vm, "DecoyGun", def_decoy);

    let aimed = fx.spawn_pickup(vm, "AimedPickup", [150.0, 0.0, 0.0], aimed_weap);
    let decoy = fx.spawn_pickup(vm, "DecoyPickup", [0.0, 45.0, 0.0], decoy_weap);

    // Maya's real BaseEyeHeight = 75.0 uu looking horizontally along +X.
    let pose = AimPose::new([0.0, 0.0, 75.0], Rotator::new(0, 0, 0)).expect("pose");

    // 1. Default stand-in height (50.0 uu) with zero PickupFlagOffset misses eye_z = 75.0 (along_s > 1.0).
    let default_interact = HostInteract::new(empty_collision());
    let before = Counters::read(vm);
    assert_eq!(
        default_interact
            .select_aimed_pickup(vm, pose, &[decoy, aimed])
            .expect("default select"),
        None
    );
    assert_eq!(Counters::read(vm), before);

    // 2. GlobalsDefinition-configured hover height (e.g., 100.0 uu) selects aimed gun over closer off-axis decoy.
    let globals_interact = HostInteract::new(empty_collision())
        .with_pickup_hover_dimensions(300.0, 100.0)
        .expect("hover dims")
        .with_pickup_range(400.0)
        .expect("range");
    let before = Counters::read(vm);
    let picked = globals_interact
        .select_aimed_pickup(vm, pose, &[decoy, aimed])
        .expect("globals select")
        .expect("must select aimed gun");
    assert_eq!(Counters::read(vm), before);
    assert_eq!(picked.pickup, aimed);

    // 3. Non-zero PickupFlagOffset on WeaponTypeDefinition shifts the hover column upward (matching pickup_targeting::tick).
    write_prop(&mut vm.space, def_aimed, "PickupFlagOffset", vec_val(fx.vec_ty, 0.0, 0.0, 40.0));
    let before = Counters::read(vm);
    let picked_offset = default_interact
        .select_aimed_pickup(vm, pose, &[decoy, aimed])
        .expect("flag offset select")
        .expect("must select aimed gun with PickupFlagOffset");
    assert_eq!(Counters::read(vm), before);
    assert_eq!(picked_offset.pickup, aimed);
}
