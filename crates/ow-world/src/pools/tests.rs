//! Tests of the pool natives, the manager, pool references, the pawn's health glue, the engine query and the level-up
//! rebase, on an invented `Engine.upk` (AGENTS.md rule 9: invented classes, values and script bodies). The natives
//! are declared in the package as the record gives their signatures, so every call goes through the key the loader
//! derives. The pool's script functions are invented bodies that call `Object.Note(int)`, which records
//! (object, number), and set the fields the natives read; they are not the game's script.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrWorld, EngineQuery, EvalCx};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_package::testkit::reflect::{property_payload, toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, CPF_OPT, CPF_OUT, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_vm::natives_core;

use super::*;
use crate::actors::{field, set_field};
use crate::levelup::{self, Recalculated};
use crate::world::{BalanceState, World};

const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC: u32 = 0x2000;

// Opcodes the invented bodies use (UE3 bytecode, as `ow-script` decodes them).
const EX_LET: u8 = 0x0F;
const EX_NO_OBJECT: u8 = 0x2A;

// ---------------------------------------------------------------------------------------------------------------
// The invented package
// ---------------------------------------------------------------------------------------------------------------

fn native(
    t: &mut ScriptToy,
    owner: i32,
    name: &str,
    params: &[Param],
    result: Option<(&str, i32)>,
    flags: u32,
) -> i32 {
    let spec = FunctionSpec::new(flags, name);
    t.function(owner, name, params, result, &[], &spec, |_| None)
        .function
}

fn p(kind: &str, name: &str, type_ref: i32) -> Param {
    Param {
        type_ref,
        ..Param::new(kind, name)
    }
}

fn out(kind: &str, name: &str, type_ref: i32) -> Param {
    Param {
        flags: CPF_OUT,
        type_ref,
        ..Param::new(kind, name)
    }
}

fn opt(kind: &str, name: &str, type_ref: i32) -> Param {
    Param {
        flags: CPF_OPT,
        type_ref,
        ..Param::new(kind, name)
    }
}

/// A static-array property of `dim` elements.
fn prop_dim(t: &mut ScriptToy, kind: &str, owner: i32, name: &str, dim: u32, type_ref: i32) -> i32 {
    let payload = property_payload(&t.none, dim, 0, &ints(&[type_ref]));
    let mut e = Export::new(t.import(&format!("{kind}Property")), name, payload);
    e.outer = owner;
    t.p.add_export_with(e)
}

/// `Note(k)` as a statement.
fn note(a: &mut Asm, note_fn: i32, k: i32) {
    a.stmt().final_function(note_fn, |a| {
        a.int_const(k);
    });
}

fn package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
        "FloatAttributeProperty",
    ]);
    let object = t.class("Object", 0);
    let note_fn = {
        let spec = FunctionSpec::new(NATIVE, "Note");
        t.function(
            object,
            "Note",
            &[Param::new("Int", "N")],
            None,
            &[],
            &spec,
            |_| None,
        )
        .function
    };
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }

    // Actor: the fields the spawn and tick rules read (as the W5-WORLD fixture declares them).
    let actor = t.class("Actor", object);
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    let values = ["PHYS_None", "PHYS_Walking"];
    payload.extend(ints(&[0, values.len() as i32]));
    for v in values {
        let bytes = t.p.fname(v, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut e = Export::new(t.import("Enum"), "EPhysics", payload);
    e.outer = actor;
    let physics = t.p.add_export_with(e);
    for b in [
        "bStatic",
        "bNoDelete",
        "bDeleteMe",
        "bPendingDelete",
        "bCollideWorld",
        "bCollideWhenPlacing",
        "bCollideActors",
        "bNetTemporary",
        "bShouldBaseAtStartup",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    for b in ["Role", "RemoteRole", "TickGroup"] {
        t.prop("Byte", actor, b, 0, 0);
    }
    t.prop("Byte", actor, "Physics", 0, physics);
    for f in ["LifeSpan", "CreationTime"] {
        t.prop("Float", actor, f, 0, 0);
    }
    for o in ["Owner", "Base", "Instigator", "WorldInfo"] {
        t.prop("Object", actor, o, 0, actor);
    }
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Struct", actor, "Rotation", 0, rotator);
    for a in ["Attached", "Touching", "GeneratedEvents", "Components", "AllComponents"] {
        toy_array_of(&mut t, actor, a, "Object", object);
    }
    let reference = toy_struct(&mut t, actor, "ResourcePoolReference", None);
    t.prop("Object", reference, "PoolManager", 0, object);
    t.prop("Byte", reference, "PoolIndexInManager", 0, 0);
    t.prop("Byte", reference, "PoolGUID", 0, 0);
    t.prop("Object", reference, "Data", 0, object);
    native(
        &mut t,
        actor,
        "IsResourcePoolValid",
        &[out("Struct", "PoolReference", reference)],
        Some(("Bool", 0)),
        NATIVE,
    );
    native(
        &mut t,
        actor,
        "GetResourcePoolCurrentValueOrDefault",
        &[
            out("Struct", "PoolReference", reference),
            Param::new("Float", "DefaultValue"),
        ],
        Some(("Float", 0)),
        NATIVE,
    );

    let world_info = t.class("WorldInfo", actor);
    for f in ["TimeSeconds", "RealTimeSeconds", "TimeDilation"] {
        t.prop("Float", world_info, f, 0, 0);
    }
    t.prop("Byte", world_info, "NetMode", 0, 0);
    // The game info the mind's skill refresh asks (review of #792, item 1).
    t.prop("Object", world_info, "Game", 0, object);
    t.prop("Object", world_info, "GRI", 0, object);

    // Definitions and resolvers.
    let pool_def = t.class("ResourcePoolDefinition", object);
    let resource = t.class("ResourceDefinition", object);
    t.prop("Object", pool_def, "Resource", 0, resource);
    t.prop_tail(
        "Class",
        resource,
        "DefaultResourcePoolClass",
        0,
        &ints(&[t.import("Class"), object]),
    );
    t.prop(
        "Object",
        resource,
        "DefaultResourcePoolDefinition",
        0,
        pool_def,
    );
    t.prop("Bool", resource, "bIntegerOnlyUpdates", 0, 0);
    t.prop("Object", resource, "ResourceContextResolver", 0, object);
    t.class("ControllerAttributeContextResolver", object);
    t.class("PawnAttributeContextResolver", object);
    t.class("GameReplicationInfoAttributeContextResolver", object);
    t.class("VehicleAttributeContextResolver", object);
    t.class("OwnerAttributeContextResolver", object);
    let class_def = t.class("CharacterClassDefinition", object);
    t.class("WillowCharacterClassDefinition", class_def);
    // The mind part's init data (lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC): on the class the mind's AIClass is.
    let init = toy_struct(&mut t, class_def, "AttributeInitializationData", None);
    t.prop("Float", init, "BaseValueConstant", 0, 0);
    t.prop("Object", init, "BaseValueAttribute", 0, object);
    t.prop("Object", init, "InitializationDefinition", 0, object);
    t.prop("Float", init, "BaseValueScaleConstant", 0, 0);
    t.prop("Struct", class_def, "BaseCommerceMarkup", 0, init);
    // The class-level part's init data (lane IMPL-LINKS-13-14, NATIVE_LINKS_13_14.md section 3).
    t.prop("Struct", class_def, "BaseEncumbranceResistance", 0, init);
    let pair = toy_struct(&mut t, class_def, "DamageModifiers", None);
    t.prop("Struct", pair, "ResistanceToImpact", 0, init);
    t.prop("Struct", pair, "ResistanceToStatusEffect", 0, init);
    for kind in levelup::DAMAGE_KINDS {
        t.prop("Struct", class_def, &format!("Base{kind}DamageModifiers"), 0, pair);
    }
    for n in levelup::RESISTANCES {
        t.prop("Struct", class_def, &format!("Base{n}ResistanceModifier"), 0, init);
    }
    // The status component: each resistance a stack attribute with its base and stack.
    let status = t.class("StatusEffectsComponent", object);
    for n in levelup::RESISTANCES {
        let name = format!("{n}ResistanceModifier");
        let stack = toy_array_of(&mut t, status, &format!("{name}ModifierStack"), "Object", object);
        let base = t.prop("Float", status, &format!("{name}BaseValue"), 1 << 62, 0);
        t.prop_tail("FloatAttribute", status, &name, 1 << 63, &ints(&[stack, base]));
    }

    // The pool, its natives and invented script bodies.
    let pool = t.class("ResourcePool", object);
    t.prop("Byte", pool, "PoolGUID", 0, 0);
    let definition = t.prop("Object", pool, "Definition", 0, pool_def);
    let provider = t.prop("Object", pool, "AssociatedProvider", 0, object);
    for b in [
        "bIsAuthoritative",
        "bCreatedAndNotModified",
        "bHasPoolBeenFullSinceLastBeingDepleted",
    ] {
        t.prop("Bool", pool, b, 0, 0);
    }
    for f in [
        "CurrentValue",
        "MinValue",
        "MaxValue",
        "MaxValueBaseValue",
        "RateRemainder",
        "PoolIdleDelayStartTime",
        "LastCurrentValue",
        "LastMinValue",
        "LastMaxValue",
    ] {
        t.prop("Float", pool, f, 0, 0);
    }
    for s in CLEARED_STACKS {
        toy_array_of(&mut t, pool, &format!("{s}ModifierStack"), "Object", object);
    }
    native(
        &mut t,
        pool,
        "GetMaxValue",
        &[opt("Bool", "bBase", 0)],
        Some(("Float", 0)),
        NATIVE,
    );
    native(
        &mut t,
        pool,
        "GetCurrentValue",
        &[],
        Some(("Float", 0)),
        NATIVE,
    );
    native(
        &mut t,
        pool,
        "SetCurrentValue",
        &[Param::new("Float", "Value")],
        None,
        NATIVE,
    );
    for n in [
        "UpdateLastValues",
        "PoolIsNowFull",
        "ClearAttributeModifierStacks",
    ] {
        native(&mut t, pool, n, &[], None, NATIVE);
    }
    let reset_idle = {
        let spec = FunctionSpec::new(NATIVE, "ResetIdleTimer");
        t.function(pool, "ResetIdleTimer", &[], None, &[], &spec, |_| None)
            .function
    };
    // InitializeAuthoritative(D, P): Definition = D; AssociatedProvider = P; Note(10).
    let spec = FunctionSpec::new(SCRIPT, "InitializeAuthoritative");
    t.function(
        pool,
        "InitializeAuthoritative",
        &[p("Object", "D", pool_def), p("Object", "P", object)],
        None,
        &[],
        &spec,
        |ids| {
            let mut a = Asm::new();
            a.stmt()
                .raw(&[EX_LET])
                .instance(definition)
                .local(ids.get("D"));
            a.stmt()
                .raw(&[EX_LET])
                .instance(provider)
                .local(ids.get("P"));
            note(&mut a, note_fn, 10);
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );
    // CalculateBaseValues(optional B): Note(20), then Note(21) when B.
    let spec = FunctionSpec::new(SCRIPT, "CalculateBaseValues");
    t.function(
        pool,
        "CalculateBaseValues",
        &[opt("Bool", "B", 0)],
        None,
        &[],
        &spec,
        |ids| {
            let mut a = Asm::new();
            note(&mut a, note_fn, 20);
            let skip = a.stmt().jump_if_not(|a| {
                a.local(ids.get("B"));
            });
            note(&mut a, note_fn, 21);
            a.patch(skip);
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );
    // ShutDown(): Definition = None; Note(30).
    let spec = FunctionSpec::new(SCRIPT, "ShutDown");
    t.function(pool, "ShutDown", &[], None, &[], &spec, |_| {
        let mut a = Asm::new();
        a.stmt()
            .raw(&[EX_LET])
            .instance(definition)
            .raw(&[EX_NO_OBJECT]);
        note(&mut a, note_fn, 30);
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    // Reinitialize(): Note(40).
    let spec = FunctionSpec::new(SCRIPT, "Reinitialize");
    t.function(pool, "Reinitialize", &[], None, &[], &spec, |_| {
        let mut a = Asm::new();
        note(&mut a, note_fn, 40);
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    t.class("ExperienceResourcePool", pool);
    t.class("AmmoResourcePool", pool);
    t.class("HealthResourcePool", pool);
    t.class("ShieldResourcePool", pool);
    t.class("OddResourcePool", pool);
    // A pool whose InitializeAuthoritative calls ResetIdleTimer, as every installed one does: Definition = D;
    // ResetIdleTimer(); Note(11).
    // A pool whose InitializeAuthoritative sets Definition, then calls a native nothing binds: it refuses in both
    // modes (review r2 of #444).
    let refusing = t.class("RefusingPool", pool);
    let unbound = t
        .function(refusing, "Unbound", &[], None, &[], &FunctionSpec::new(NATIVE, "Unbound"), |_| None)
        .function;
    t.function(
        refusing,
        "InitializeAuthoritative",
        &[p("Object", "D", pool_def), p("Object", "P", object)],
        None,
        &[],
        &FunctionSpec::new(SCRIPT, "InitializeAuthoritative"),
        |ids| {
            let mut a = Asm::new();
            a.stmt().raw(&[EX_LET]).instance(definition).local(ids.get("D"));
            a.stmt().final_function(unbound, |_| {});
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );
    let timed = t.class("TimedPool", pool);
    let spec = FunctionSpec::new(SCRIPT, "InitializeAuthoritative");
    t.function(
        timed,
        "InitializeAuthoritative",
        &[p("Object", "D", pool_def), p("Object", "P", object)],
        None,
        &[],
        &spec,
        |ids| {
            let mut a = Asm::new();
            a.stmt()
                .raw(&[EX_LET])
                .instance(definition)
                .local(ids.get("D"));
            a.stmt().final_function(reset_idle, |_| {});
            note(&mut a, note_fn, 11);
            a.stmt().return_nothing();
            a.end();
            Some(a)
        },
    );

    let refusing_shutdown = t.class("RefusingShutDownPool", pool);
    let spec = FunctionSpec::new(SCRIPT, "ShutDown");
    t.function(refusing_shutdown, "ShutDown", &[], None, &[], &spec, |_| {
        let mut a = Asm::new();
        a.stmt().final_function(reset_idle, |_| {});
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });

    // The manager.
    let manager = t.class("ResourcePoolManager", actor);
    prop_dim(&mut t, "Object", manager, "ResourcePools", 16, pool);
    t.prop("Byte", manager, "NextPoolGUID", 0, 0);
    native(
        &mut t,
        manager,
        "CreatePool",
        &[
            out("Object", "Mgr", manager),
            p("Object", "ActorOwner", actor),
            p("Object", "PoolDefinition", pool_def),
            opt("Bool", "bReinitializeExistingPool", 0),
        ],
        Some(("Struct", reference)),
        NATIVE | STATIC,
    );
    let create_at = native(
        &mut t,
        manager,
        "CreatePoolAtIndex",
        &[
            out("Object", "Mgr", manager),
            p("Object", "ActorOwner", actor),
            p("Object", "PoolDefinition", pool_def),
            Param::new("Int", "Index"),
            Param::new("Byte", "PoolGUID"),
        ],
        Some(("Object", pool)),
        NATIVE | STATIC,
    );
    native(
        &mut t,
        manager,
        "InternalCreatePoolAtIndex",
        &[
            p("Object", "PoolDefinition", pool_def),
            Param::new("Int", "Index"),
            Param::new("Byte", "PoolGUID"),
        ],
        Some(("Object", pool)),
        NATIVE,
    );
    native(
        &mut t,
        manager,
        "DeletePoolByReference",
        &[out("Struct", "PoolReference", reference)],
        None,
        NATIVE | STATIC,
    );
    native(
        &mut t,
        manager,
        "DeletePool",
        &[
            p("Object", "Mgr", manager),
            p("Struct", "PoolReference", reference),
        ],
        None,
        NATIVE | STATIC,
    );
    native(
        &mut t,
        manager,
        "DeletePoolAtIndex",
        &[Param::new("Int", "Index")],
        None,
        NATIVE,
    );
    native(
        &mut t,
        manager,
        "DeleteAllPools",
        &[p("Object", "Mgr", manager)],
        None,
        NATIVE | STATIC,
    );
    native(
        &mut t,
        manager,
        "HasResourcePoolForResourceDefinition",
        &[p("Object", "Resource", resource)],
        Some(("Bool", 0)),
        NATIVE,
    );
    native(
        &mut t,
        manager,
        "GetResourcePoolForResourceDefinition",
        &[
            out("Object", "Mgr", manager),
            p("Object", "ActorOwner", actor),
            p("Object", "Resource", resource),
        ],
        Some(("Struct", reference)),
        NATIVE | STATIC,
    );
    native(
        &mut t,
        manager,
        "CreateResourcePoolManagerIfNecessary",
        &[
            out("Object", "Mgr", manager),
            p("Object", "ActorOwner", actor),
        ],
        None,
        NATIVE | STATIC,
    );
    native(
        &mut t,
        manager,
        "RecalculateBaseValues",
        &[p("Object", "Mgr", manager)],
        None,
        NATIVE | STATIC,
    );

    // Pawn and controllers.
    let pawn = t.class("Pawn", actor);
    let controller = t.class("Controller", actor);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.prop("Struct", pawn, "HealthPool", 0, reference);
    t.prop("Float", pawn, "HealthVar", 0, 0);
    t.prop("Float", pawn, "HealthMaxVar", 0, 0);
    t.prop("Object", pawn, "StatusEffectComp", 0, object);
    t.prop("Float", pawn, "CommerceMarkup", 0, 0);
    // The class-level part's thirteen pawn values: the encumbrance resistance and twelve stack attributes.
    t.prop("Float", pawn, "EncumbranceResistance", 0, 0);
    for kind in levelup::DAMAGE_KINDS {
        for part in ["Impact", "StatusEffect"] {
            let name = format!("{kind}{part}DamageModifier");
            let stack = toy_array_of(&mut t, pawn, &format!("{name}ModifierStack"), "Object", object);
            let base = t.prop("Float", pawn, &format!("{name}BaseValue"), 1 << 62, 0);
            t.prop_tail("FloatAttribute", pawn, &name, 1 << 63, &ints(&[stack, base]));
        }
    }
    // The spawn's balance step (lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC): the script the step runs, native here so
    // a test can see the call.
    native(
        &mut t,
        pawn,
        "InitializeBalanceDefinitionState",
        &[p("Object", "Balance", object), Param::new("Int", "GradeIndex")],
        None,
        NATIVE,
    );
    native(
        &mut t,
        pawn,
        "SetHealthResourcePoolDefinition",
        &[
            out("Object", "ResourcePoolManager", manager),
            p("Object", "Definition", pool_def),
        ],
        None,
        NATIVE,
    );
    native(&mut t, pawn, "GetHealth", &[], Some(("Float", 0)), NATIVE);
    native(
        &mut t,
        pawn,
        "SetHealth",
        &[Param::new("Float", "NewHealth")],
        None,
        NATIVE,
    );
    native(
        &mut t,
        pawn,
        "GetMaxHealth",
        &[],
        Some(("Float", 0)),
        NATIVE,
    );
    native(
        &mut t,
        pawn,
        "SetMaxHealth",
        &[Param::new("Float", "NewMaxHealth")],
        None,
        NATIVE,
    );
    let vehicle = t.class("Vehicle", pawn);
    t.prop("Object", pawn, "DrivenVehicle", 0, vehicle);
    let willow_vehicle_base = t.class("WillowVehicleBase", vehicle);
    let willow_vehicle = t.class("WillowVehicle", willow_vehicle_base);
    t.prop("Object", willow_vehicle, "ResourcePoolManager", 0, manager);
    t.class("WillowWeaponPawn", willow_vehicle_base);
    let gri = t.class("GameReplicationInfo", actor);
    t.prop("Object", gri, "ResourcePoolManager", 0, manager);
    t.prop("Object", controller, "Pawn", 0, pawn);
    t.prop("Object", controller, "ResourcePoolManager", 0, manager);
    t.prop("Object", controller, "CharacterClass", 0, class_def);
    native(
        &mut t,
        controller,
        "GetResourcePoolForResourceDefinition",
        &[
            p("Object", "Resource", resource),
            opt("Bool", "bCreatePoolIfOneDoesntExist", 0),
        ],
        Some(("Struct", reference)),
        NATIVE,
    );
    native(
        &mut t,
        controller,
        "RecalculateAttributeInitializedState",
        &[],
        None,
        NATIVE,
    );
    let player = t.class("WillowPlayerController", controller);
    t.prop("Object", player, "MyWillowPawn", 0, pawn);
    native(
        &mut t,
        player,
        "RecalculateAttributeInitializedState",
        &[],
        None,
        NATIVE,
    );
    // The mind's two fields its RecalculateAttributeInitializedState override reads (NATIVE_MIND_ROUTE.md section 3).
    let mind = t.class("WillowMind", controller);
    t.prop("Object", mind, "AIClass", 0, class_def);
    t.prop("Object", mind, "MyWillowPawn", 0, pawn);
    native(&mut t, mind, "RecalculateAttributeInitializedState", &[], None, NATIVE);
    // A controller-like class without CharacterClass, Pawn or MyWillowPawn, as the C++ fixtures declare it.
    let bare = t.class("BareController", actor);
    t.prop("Object", bare, "ResourcePoolManager", 0, manager);
    t.class("Thing", object);
    // A modifier for the class-level part's stack test (the stack fold reads Type and Value).
    let modifier = t.class("AttributeModifier", object);
    t.prop("Byte", modifier, "Type", 0, 0);
    t.prop("Float", modifier, "Value", 0, 0);
    // Script caller that passes a fixed-array element (`Managers[3]`) or scalar property to `out Mgr`.
    let caller_cls = t.class("MgrArrayCaller", object);
    let managers = prop_dim(&mut t, "Object", caller_cls, "Managers", 4, manager);
    let mgr_scalar = t.prop("Object", caller_cls, "SingleMgr", 0, manager);
    t.function(
        caller_cls,
        "CallArrayElem",
        &[p("Object", "Owner", actor), p("Object", "Def", pool_def)],
        Some(("Object", pool)),
        &[],
        &FunctionSpec::new(SCRIPT, "CallArrayElem"),
        |ids| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04]).class_context(manager, |a| {
                a.final_function(create_at, |a| {
                    // Managers[3]: EX_ArrayElement (0x1A), index, base property.
                    a.raw(&[0x1A]).int_const(3).instance(managers);
                    a.local(ids.get("Owner"));
                    a.local(ids.get("Def"));
                    a.int_const(0);
                    a.byte_const(7);
                });
            });
            a.end();
            Some(a)
        },
    );
    t.function(
        caller_cls,
        "CallUnchangedOut",
        &[p("Object", "Owner", actor), p("Object", "Def", pool_def)],
        Some(("Object", pool)),
        &[],
        &FunctionSpec::new(SCRIPT, "CallUnchangedOut"),
        |ids| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04]).class_context(manager, |a| {
                a.final_function(create_at, |a| {
                    a.instance(mgr_scalar);
                    a.local(ids.get("Owner"));
                    a.local(ids.get("Def"));
                    a.int_const(99);
                    a.byte_const(1);
                });
            });
            a.end();
            Some(a)
        },
    );
    t.p.build()
}

// ---------------------------------------------------------------------------------------------------------------
// The fixture
// ---------------------------------------------------------------------------------------------------------------

static NEXT: AtomicU32 = AtomicU32::new(0);

fn snapshot() -> BalanceSnapshot {
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(8),
        GameStage(8),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .unwrap()
}

struct Fx {
    w: World,
    wi: ObjRef,
    notes: Rc<RefCell<Vec<(ObjRef, i32)>>>,
    /// Review of #792, item 1: when set, each `Note` also records this object's property, in `trace`.
    watch: Rc<RefCell<Option<(ObjRef, String)>>>,
    trace: Rc<RefCell<Vec<String>>>,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx() -> Fx {
    fx_mode(ParityMode::Off)
}

fn fx_mode(mode: ParityMode) -> Fx {
    fx_mode_with_attrs(mode, Rc::new(AttributeSystem::new_empty()))
}

fn fx_mode_with_attrs(mode: ParityMode, attrs: Rc<AttributeSystem>) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-world-pools-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = package();
    let willow = willow_package();
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", &bytes), ("WillowGame.upk", &willow)],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        attrs,
        mode,
    );
    let notes = Rc::new(RefCell::new(Vec::new()));
    let sink = notes.clone();
    let watch: Rc<RefCell<Option<(ObjRef, String)>>> = Rc::new(RefCell::new(None));
    let trace = Rc::new(RefCell::new(Vec::new()));
    let (watched, traced) = (watch.clone(), trace.clone());
    vm.register_native(
        "Object.Note(int)",
        Rc::new(move |c: &mut NativeCall<'_>| {
            let k = match c.arg(0)? {
                Value::Int(k) => *k,
                other => panic!("Note got {other:?}"),
            };
            sink.borrow_mut()
                .push((c.this.expect("Note on an object"), k));
            if let Some((o, name)) = watched.borrow().clone() {
                let v = field(&c.vm.space, o, &name)?;
                traced.borrow_mut().push(format!("note {k}: {name} {v:?}"));
            }
            Ok(Value::None)
        }),
    )
    .unwrap();
    let mut w = World::new(vm, BalanceState::new(snapshot()), &[&natives_core::Pack]).unwrap();
    for class in [
        "Actor",
        "WorldInfo",
        "Pawn",
        "Vehicle",
        "Controller",
        "WillowPlayerController",
        "WillowMind",
        "ResourcePoolManager",
    ] {
        let cdo =
            w.vm.defs
                .class_default(&mut w.vm.space, &format!("Engine.{class}"))
                .unwrap();
        set_field(&mut w.vm.space, cdo, "Role", Value::Byte(3)).unwrap();
    }
    let c = w.vm.find_class("Engine.WorldInfo").unwrap();
    let wi = ow_vm::interp::instantiate_from_defaults(&mut w.vm, c).unwrap();
    set_field(&mut w.vm.space, wi, "TimeDilation", Value::Float(1.0)).unwrap();
    set_field(&mut w.vm.space, wi, "TimeSeconds", Value::Float(12.5)).unwrap();
    w.actors().borrow_mut().place_world_info(wi).unwrap();
    w.actors().borrow_mut().begin_play();
    Fx { w, wi, notes, watch, trace, dir }
}

impl Fx {
    fn vm(&mut self) -> &mut Vm {
        &mut self.w.vm
    }

    fn new_obj(&mut self, class: &str) -> ObjRef {
        self.new_obj_in(&format!("Engine.{class}"))
    }

    fn new_obj_in(&mut self, path: &str) -> ObjRef {
        let c = self.vm().find_class(path).unwrap();
        ow_vm::interp::instantiate_from_defaults(self.vm(), c).unwrap()
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        field(&self.w.vm.space, o, name).unwrap()
    }

    fn f(&self, o: ObjRef, name: &str) -> f32 {
        match self.get(o, name) {
            Value::Float(f) => f,
            other => panic!("{name} is {other:?}"),
        }
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        set_field(&mut self.vm().space, o, name, v).unwrap();
    }

    fn setf(&mut self, o: ObjRef, name: &str, v: f32) {
        self.set(o, name, Value::Float(v));
    }

    fn call(
        &mut self,
        function: &str,
        this: Option<ObjRef>,
        args: Vec<Value>,
    ) -> Result<ow_vm::api::CallResult, VmError> {
        let f = self.vm().find_function(&format!("Engine.{function}"))?;
        self.vm().call(f, this, args)
    }

    fn ret(&mut self, function: &str, this: Option<ObjRef>, args: Vec<Value>) -> Value {
        self.call(function, this, args).unwrap().ret
    }

    fn noted(&self, o: ObjRef) -> Vec<i32> {
        self.notes
            .borrow()
            .iter()
            .filter(|(x, _)| *x == o)
            .map(|&(_, k)| k)
            .collect()
    }

    fn ref_ty(&self) -> StructId {
        self.w
            .vm
            .space
            .classes
            .struct_by_path("Engine.Actor.ResourcePoolReference")
            .unwrap()
    }

    fn ref_value(&self, r: PoolRef) -> Value {
        ref_value(&self.w.vm.space, self.ref_ty(), r).unwrap()
    }

    fn read(&self, v: &Value) -> PoolRef {
        read_ref(&self.w.vm.space, v).unwrap()
    }

    /// A resource whose pools are `ResourcePool` (or `class`), and a pool definition for it.
    fn resource_with(&mut self, class: &str) -> (ObjRef, ObjRef) {
        let resource = self.new_obj("ResourceDefinition");
        let c = self.vm().find_class(&format!("Engine.{class}")).unwrap();
        self.set(resource, "DefaultResourcePoolClass", Value::Class(Some(c)));
        let def = self.new_obj("ResourcePoolDefinition");
        self.set(def, "Resource", Value::Object(Some(resource)));
        self.set(
            resource,
            "DefaultResourcePoolDefinition",
            Value::Object(Some(def)),
        );
        (resource, def)
    }

    fn resource(&mut self) -> (ObjRef, ObjRef) {
        self.resource_with("ResourcePool")
    }

    /// A controller with authority and an empty manager it owns.
    fn controller_with_manager(&mut self, class: &str) -> (ObjRef, ObjRef) {
        let controller = self.new_obj(class);
        let m = self.new_obj("ResourcePoolManager");
        self.set(m, "Owner", Value::Object(Some(controller)));
        self.set(controller, "ResourcePoolManager", Value::Object(Some(m)));
        (controller, m)
    }

    /// `CreatePool(m, owner, def, reinit)`: the reference and the manager written back.
    fn create(
        &mut self,
        m: Option<ObjRef>,
        owner: Option<ObjRef>,
        def: Option<ObjRef>,
        reinit: bool,
    ) -> (PoolRef, Option<ObjRef>) {
        let r = self
            .call(
                "ResourcePoolManager.CreatePool",
                None,
                vec![
                    Value::Object(m),
                    Value::Object(owner),
                    Value::Object(def),
                    Value::Bool(reinit),
                ],
            )
            .unwrap();
        let mgr = match &r.outs[0] {
            Value::Object(o) => *o,
            other => panic!("Mgr {other:?}"),
        };
        (self.read(&r.ret), mgr)
    }

    /// A pool made directly (authoritative, with the given definition), for the pool-native tests.
    fn pool(&mut self, class: &str) -> ObjRef {
        let o = self.new_obj(class);
        self.set(o, "bIsAuthoritative", Value::Bool(true));
        o
    }
}

fn run(f: impl FnOnce() + Send) {
    ow_vm::interp::on_vm_stack(f).unwrap();
}

fn vm_missing(e: VmError) -> Missing {
    match e {
        VmError::NotYet(n) => n.missing,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The pool natives
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn get_max_value_gives_the_base_companion_or_the_effective_maximum() {
    run(|| {
        let mut x = fx();
        let pool = x.pool("ResourcePool");
        x.setf(pool, "MaxValueBaseValue", 80.0);
        x.setf(pool, "MaxValue", 96.0);
        x.setf(pool, "CurrentValue", 33.0);
        assert_eq!(
            x.ret(
                "ResourcePool.GetMaxValue",
                Some(pool),
                vec![Value::Bool(true)]
            ),
            Value::Float(80.0)
        );
        assert_eq!(
            x.ret(
                "ResourcePool.GetMaxValue",
                Some(pool),
                vec![Value::Bool(false)]
            ),
            Value::Float(96.0)
        );
        assert_eq!(
            x.ret("ResourcePool.GetMaxValue", Some(pool), vec![]),
            Value::Float(96.0),
            "omitted: effective"
        );
        assert_eq!(
            x.ret("ResourcePool.GetCurrentValue", Some(pool), vec![]),
            Value::Float(33.0)
        );
    });
}

#[test]
fn set_current_value_clamps_minimum_first_and_stamps_the_world_time() {
    run(|| {
        let mut x = fx();
        let pool = x.pool("ResourcePool");
        x.setf(pool, "MinValue", 0.0);
        x.setf(pool, "MaxValue", 50.0);
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(70.0)],
        );
        assert_eq!(x.f(pool, "CurrentValue"), 50.0);
        assert_eq!(
            x.f(pool, "PoolIdleDelayStartTime"),
            12.5,
            "the world's TimeSeconds"
        );
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(-4.0)],
        );
        assert_eq!(x.f(pool, "CurrentValue"), 0.0);
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(17.25)],
        );
        assert_eq!(x.f(pool, "CurrentValue"), 17.25);
        // A minimum above the maximum wins.
        x.setf(pool, "MinValue", 60.0);
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(10.0)],
        );
        assert_eq!(x.f(pool, "CurrentValue"), 60.0);
        // Not authoritative: nothing at all.
        x.set(pool, "bIsAuthoritative", Value::Bool(false));
        x.setf(pool, "PoolIdleDelayStartTime", 1.0);
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(5.0)],
        );
        assert_eq!(x.f(pool, "CurrentValue"), 60.0);
        assert_eq!(x.f(pool, "PoolIdleDelayStartTime"), 1.0);
    });
}

#[test]
fn an_integer_only_resource_truncates_value_and_maximum_and_keeps_the_fraction() {
    run(|| {
        let mut x = fx();
        let (resource, def) = x.resource();
        x.set(resource, "bIntegerOnlyUpdates", Value::Bool(true));
        let pool = x.pool("ResourcePool");
        x.set(pool, "Definition", Value::Object(Some(def)));
        x.setf(pool, "MaxValue", 40.9);
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(12.75)],
        );
        assert_eq!(x.f(pool, "CurrentValue"), 12.0);
        assert_eq!(x.f(pool, "RateRemainder"), 0.75);
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(45.5)],
        );
        assert_eq!(
            x.f(pool, "CurrentValue"),
            40.0,
            "the maximum is truncated too"
        );
        assert_eq!(x.f(pool, "RateRemainder"), 0.5);
    });
}

#[test]
fn a_subclass_pools_current_value_hook_is_no_op_for_known_pools_and_guards_shield_without_handler() {
    run(|| {
        let mut x = fx();
        // ExperienceResourcePool and AmmoResourcePool have empty hooks (NATIVE_RESOURCE_POOL_GAPS.md section 1.1).
        for cls in ["ExperienceResourcePool", "AmmoResourcePool"] {
            let pool = x.pool(cls);
            x.setf(pool, "MaxValue", 50.0);
            x.ret(
                "ResourcePool.SetCurrentValue",
                Some(pool),
                vec![Value::Float(5.0)],
            );
            assert_eq!(x.f(pool, "CurrentValue"), 5.0, "{cls}");
        }
        // ShieldResourcePool requires ResetIdleTimerOff in Off mode (service-wiring guard) before any write.
        let shield = x.pool("ShieldResourcePool");
        x.setf(shield, "MaxValue", 50.0);
        let e = x
            .call(
                "ResourcePool.SetCurrentValue",
                Some(shield),
                vec![Value::Float(5.0)],
            )
            .unwrap_err();
        assert!(matches!(vm_missing(e), Missing::NotRead));
        assert_eq!(
            x.f(shield, "CurrentValue"),
            0.0,
            "refused before anything is written"
        );

        let mut r = fx_mode(ParityMode::Reference);
        let pool = r.pool("ShieldResourcePool");
        r.setf(pool, "MaxValue", 50.0);
        r.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(5.0)],
        );
        assert_eq!(r.f(pool, "CurrentValue"), 5.0);
    });
}

#[test]
fn update_last_values_and_pool_is_now_full_follow_the_record() {
    run(|| {
        let mut x = fx();
        let pool = x.pool("ResourcePool");
        x.set(pool, "bCreatedAndNotModified", Value::Bool(true));
        x.setf(pool, "MinValue", 2.0);
        x.setf(pool, "MaxValue", 9.0);
        x.setf(pool, "CurrentValue", 0.00005);
        x.ret("ResourcePool.UpdateLastValues", Some(pool), vec![]);
        assert_eq!(
            x.get(pool, "bCreatedAndNotModified"),
            Value::Bool(true),
            "moved 0.00005: not more than 0.0001"
        );
        assert_eq!(x.f(pool, "LastMinValue"), 2.0);
        assert_eq!(x.f(pool, "LastMaxValue"), 9.0);
        x.setf(pool, "CurrentValue", 7.0);
        x.ret("ResourcePool.UpdateLastValues", Some(pool), vec![]);
        assert_eq!(x.get(pool, "bCreatedAndNotModified"), Value::Bool(false));
        assert_eq!(x.f(pool, "LastCurrentValue"), 7.0);

        x.setf(pool, "MinValue", 9.0);
        x.ret("ResourcePool.PoolIsNowFull", Some(pool), vec![]);
        assert_eq!(
            x.get(pool, "bHasPoolBeenFullSinceLastBeingDepleted"),
            Value::Bool(false),
            "min not below max"
        );
        x.setf(pool, "MinValue", 0.0);
        x.ret("ResourcePool.PoolIsNowFull", Some(pool), vec![]);
        assert_eq!(
            x.get(pool, "bHasPoolBeenFullSinceLastBeingDepleted"),
            Value::Bool(true)
        );
    });
}

#[test]
fn reset_idle_timer_is_not_yet_in_off_and_the_c_stamp_in_reference() {
    run(|| {
        let mut x = fx();
        let pool = x.pool("ResourcePool");
        let e = x
            .call("ResourcePool.ResetIdleTimer", Some(pool), vec![])
            .unwrap_err();
        assert!(matches!(vm_missing(e), Missing::NotRead));
        let mut r = fx_mode(ParityMode::Reference);
        let pool = r.pool("ResourcePool");
        r.ret("ResourcePool.ResetIdleTimer", Some(pool), vec![]);
        assert_eq!(r.f(pool, "PoolIdleDelayStartTime"), 12.5);
    });
}

#[test]
fn clear_attribute_modifier_stacks_empties_the_seven_stacks_and_recomputes_nothing() {
    run(|| {
        let mut x = fx();
        let pool = x.pool("ResourcePool");
        let thing = x.new_obj("Thing");
        for s in CLEARED_STACKS {
            x.set(
                pool,
                &format!("{s}ModifierStack"),
                Value::array(vec![Value::Object(Some(thing))]),
            );
        }
        x.setf(pool, "MaxValue", 120.0);
        x.ret(
            "ResourcePool.ClearAttributeModifierStacks",
            Some(pool),
            vec![],
        );
        for s in CLEARED_STACKS {
            assert_eq!(
                x.get(pool, &format!("{s}ModifierStack")),
                Value::array(vec![]),
                "{s}"
            );
        }
        assert_eq!(x.f(pool, "MaxValue"), 120.0, "no recompute");
    });
}

// ---------------------------------------------------------------------------------------------------------------
// References and the manager
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_first_pool_lands_in_slot_0_with_guid_0_and_runs_initialize_authoritative() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (resource, def) = x.resource();
        let (r, mgr) = x.create(Some(m), Some(controller), Some(def), false);
        assert_eq!(mgr, Some(m));
        let pool = r.data.expect("created");
        assert_eq!((r.manager, r.index, r.guid), (Some(m), 0, 0));
        assert_eq!(slot(&x.w.vm.space, m, 0).unwrap(), Some(pool));
        assert_eq!(x.get(pool, "PoolGUID"), Value::Byte(0));
        assert_eq!(x.get(m, "NextPoolGUID"), Value::Byte(1));
        assert_eq!(x.noted(pool), vec![10], "InitializeAuthoritative ran");
        assert_eq!(x.get(pool, "Definition"), Value::Object(Some(def)));
        assert_eq!(
            x.get(pool, "AssociatedProvider"),
            Value::Object(Some(controller)),
            "the manager's Owner"
        );
        let maps = x.w.vm.service::<PoolMaps>().unwrap();
        assert_eq!(maps.borrow().slot(m, resource), Some(0));
        // The reference resolves.
        assert_eq!(
            resolve(&x.w.vm.space, PoolRef { data: None, ..r })
                .unwrap()
                .1,
            Some(pool)
        );
    });
}

#[test]
fn a_second_pool_for_one_resource_is_refused_unless_reinitialised() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (resource, def) = x.resource();
        let (first, _) = x.create(Some(m), Some(controller), Some(def), false);
        let pool = first.data.unwrap();
        // Another definition naming the same resource is a match too.
        let other = x.new_obj("ResourcePoolDefinition");
        x.set(other, "Resource", Value::Object(Some(resource)));
        let (r, _) = x.create(Some(m), Some(controller), Some(other), false);
        assert_eq!(r, PoolRef::INVALID);
        assert_eq!(x.get(m, "NextPoolGUID"), Value::Byte(1), "nothing changed");
        // Reinitialise: the pool's Reinitialize runs, a new GUID that the pool does not carry.
        let (r, _) = x.create(Some(m), Some(controller), Some(def), true);
        assert_eq!((r.manager, r.index, r.guid, r.data), (Some(m), 0, 1, None));
        assert_eq!(x.noted(pool), vec![10, 40]);
        assert_eq!(x.get(pool, "PoolGUID"), Value::Byte(0));
        assert_eq!(
            resolve(&x.w.vm.space, r).unwrap().1,
            None,
            "the quirk: it does not validate"
        );
    });
}

#[test]
fn deleted_slots_are_reused_lowest_first_and_old_references_go_stale() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let mut refs = Vec::new();
        let mut resources = Vec::new();
        for _ in 0..3 {
            let (res, def) = x.resource();
            resources.push(res);
            refs.push(x.create(Some(m), Some(controller), Some(def), false).0);
        }
        assert_eq!(
            refs.iter().map(|r| r.index).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let old = refs[1];
        let pool1 = old.data.unwrap();
        x.ret(
            "ResourcePoolManager.DeletePoolAtIndex",
            Some(m),
            vec![Value::Int(1)],
        );
        assert_eq!(x.noted(pool1), vec![10, 30], "ShutDown ran");
        assert_eq!(slot(&x.w.vm.space, m, 1).unwrap(), None);
        assert_eq!(
            x.w.vm
                .service::<PoolMaps>()
                .unwrap()
                .borrow()
                .slot(m, resources[1]),
            None
        );
        let (_, def) = x.resource();
        let (r, _) = x.create(Some(m), Some(controller), Some(def), false);
        assert_eq!(
            (r.index, r.guid),
            (1, 3),
            "the lowest free slot, the next GUID"
        );
        assert_eq!(
            resolve(&x.w.vm.space, old).unwrap().1,
            None,
            "the old reference to slot 1 is stale"
        );
        // An index out of range or an empty slot is nothing.
        x.ret(
            "ResourcePoolManager.DeletePoolAtIndex",
            Some(m),
            vec![Value::Int(16)],
        );
        x.ret(
            "ResourcePoolManager.DeletePoolAtIndex",
            Some(m),
            vec![Value::Int(-1)],
        );
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap().len(), 3);
    });
}

#[test]
fn a_full_manager_logs_and_refuses_the_seventeenth_resource() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        for i in 0..16u8 {
            let (_, def) = x.resource();
            assert_eq!(
                x.create(Some(m), Some(controller), Some(def), false)
                    .0
                    .index,
                i
            );
        }
        let (_, def) = x.resource();
        let before = x.w.vm.log.len();
        assert_eq!(
            x.create(Some(m), Some(controller), Some(def), false).0,
            PoolRef::INVALID
        );
        assert!(
            x.w.vm.log[before..]
                .iter()
                .any(|l| l.starts_with("Too many ResourcePools"))
        );
        assert_eq!(x.get(m, "NextPoolGUID"), Value::Byte(16), "no GUID spent");
    });
}

#[test]
fn create_pool_needs_a_definition_and_an_authoritative_manager() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        assert_eq!(
            x.create(Some(m), Some(controller), None, false).0,
            PoolRef::INVALID
        );
        x.set(m, "Role", Value::Byte(2));
        let (_, def) = x.resource();
        let (r, mgr) = x.create(Some(m), Some(controller), Some(def), false);
        assert_eq!((r, mgr), (PoolRef::INVALID, Some(m)));
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap(), vec![]);
    });
}

#[test]
fn a_manager_is_spawned_for_an_authoritative_owner_only() {
    run(|| {
        let mut x = fx();
        let controller = x.new_obj("Controller");
        let (_, def) = x.resource();
        let (r, mgr) = x.create(None, Some(controller), Some(def), false);
        let m = mgr.expect("spawned");
        assert_eq!(x.get(m, "Owner"), Value::Object(Some(controller)));
        assert!(
            x.w.actors().borrow().list().contains(&m),
            "a spawned actor of the level"
        );
        assert_eq!((r.manager, r.index), (Some(m), 0));
        assert_eq!(
            x.get(r.data.unwrap(), "AssociatedProvider"),
            Value::Object(Some(controller))
        );
        // No owner, or an owner without authority: no manager.
        let r = x
            .call(
                "ResourcePoolManager.CreateResourcePoolManagerIfNecessary",
                None,
                vec![Value::Object(None), Value::Object(None)],
            )
            .unwrap();
        assert_eq!(r.outs[0], Value::Object(None));
        x.set(controller, "Role", Value::Byte(1));
        let r = x
            .call(
                "ResourcePoolManager.CreateResourcePoolManagerIfNecessary",
                None,
                vec![Value::Object(None), Value::Object(Some(controller))],
            )
            .unwrap();
        assert_eq!(r.outs[0], Value::Object(None));
        // A manager already given is kept.
        let r = x
            .call(
                "ResourcePoolManager.CreateResourcePoolManagerIfNecessary",
                None,
                vec![Value::Object(Some(m)), Value::Object(None)],
            )
            .unwrap();
        assert_eq!(r.outs[0], Value::Object(Some(m)));
    });
}

#[test]
fn a_non_authoritative_manager_only_sets_the_definition() {
    run(|| {
        let mut x = fx();
        let (_, m) = x.controller_with_manager("Controller");
        x.set(m, "Role", Value::Byte(1));
        let (_, def) = x.resource();
        let made = x.ret(
            "ResourcePoolManager.InternalCreatePoolAtIndex",
            Some(m),
            vec![Value::Object(Some(def)), Value::Int(4), Value::Byte(9)],
        );
        let Value::Object(Some(pool)) = made else {
            panic!("{made:?}")
        };
        assert_eq!(slot(&x.w.vm.space, m, 4).unwrap(), Some(pool));
        assert_eq!(x.get(pool, "PoolGUID"), Value::Byte(9));
        assert_eq!(x.get(pool, "Definition"), Value::Object(Some(def)));
        assert_eq!(
            x.noted(pool),
            Vec::<i32>::new(),
            "no InitializeAuthoritative"
        );
        // A used slot, an index past 15 or no definition: None.
        for args in [
            vec![Value::Object(Some(def)), Value::Int(4), Value::Byte(1)],
            vec![Value::Object(Some(def)), Value::Int(16), Value::Byte(1)],
            vec![Value::Object(None), Value::Int(5), Value::Byte(1)],
        ] {
            assert_eq!(
                x.ret(
                    "ResourcePoolManager.InternalCreatePoolAtIndex",
                    Some(m),
                    args
                ),
                Value::Object(None)
            );
        }
        // CreatePoolAtIndex with Mgr == None and Owner == None: ensure_manager returns None, so None without error
        // (NATIVE_RESOURCE_POOL_GAPS.md section 2.1).
        let call = x
            .call(
                "ResourcePoolManager.CreatePoolAtIndex",
                None,
                vec![
                    Value::Object(None),
                    Value::Object(None),
                    Value::Object(Some(def)),
                    Value::Int(0),
                    Value::Byte(0),
                ],
            )
            .unwrap();
        assert_eq!(call.ret, Value::Object(None));
        assert_eq!(call.outs[0], Value::Object(None));
    });
}

#[test]
fn references_resolve_only_with_a_matching_guid_in_range() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (_, def) = x.resource();
        let (r, _) = x.create(Some(m), Some(controller), Some(def), false);
        let pool = r.data.unwrap();
        let space = &x.w.vm.space;
        let bare = PoolRef { data: None, ..r };
        assert_eq!(
            resolve(space, bare).unwrap(),
            (r, Some(pool)),
            "valid: the cache is filled"
        );
        let wrong = PoolRef {
            guid: 7,
            data: Some(pool),
            ..r
        };
        assert_eq!(
            resolve(space, wrong).unwrap(),
            (
                PoolRef {
                    data: None,
                    ..wrong
                },
                None
            ),
            "the cache is cleared"
        );
        for bad in [
            PoolRef { index: 16, ..bare },
            PoolRef { index: 3, ..bare },
            PoolRef {
                manager: None,
                ..bare
            },
            PoolRef::INVALID,
        ] {
            assert_eq!(resolve(space, bad).unwrap().1, None);
        }
        // IsResourcePoolValid and GetResourcePoolCurrentValueOrDefault refresh the caller's cache.
        x.setf(pool, "CurrentValue", 61.0);
        let call = x
            .call(
                "Actor.IsResourcePoolValid",
                Some(controller),
                vec![x.ref_value(bare)],
            )
            .unwrap();
        assert_eq!(call.ret, Value::Bool(true));
        assert_eq!(x.read(&call.outs[0]), r);
        let call = x
            .call(
                "Actor.GetResourcePoolCurrentValueOrDefault",
                Some(controller),
                vec![x.ref_value(bare), Value::Float(-1.0)],
            )
            .unwrap();
        assert_eq!((call.ret, x.read(&call.outs[0])), (Value::Float(61.0), r));
        let call = x
            .call(
                "Actor.GetResourcePoolCurrentValueOrDefault",
                Some(controller),
                vec![x.ref_value(wrong), Value::Float(-1.0)],
            )
            .unwrap();
        assert_eq!(call.ret, Value::Float(-1.0));
        assert_eq!(x.read(&call.outs[0]).data, None);
    });
}

#[test]
fn delete_by_reference_deletes_the_maps_slot_and_always_invalidates() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (_, def) = x.resource();
        let (r, _) = x.create(Some(m), Some(controller), Some(def), false);
        let pool = r.data.unwrap();
        // A stale reference deletes nothing, and is invalid afterwards.
        let stale = PoolRef { guid: 9, ..r };
        let call = x
            .call(
                "ResourcePoolManager.DeletePoolByReference",
                None,
                vec![x.ref_value(stale)],
            )
            .unwrap();
        assert_eq!(x.read(&call.outs[0]), PoolRef::INVALID);
        assert_eq!(slot(&x.w.vm.space, m, 0).unwrap(), Some(pool));
        let call = x
            .call(
                "ResourcePoolManager.DeletePoolByReference",
                None,
                vec![x.ref_value(r)],
            )
            .unwrap();
        assert_eq!(x.read(&call.outs[0]), PoolRef::INVALID);
        assert_eq!(slot(&x.w.vm.space, m, 0).unwrap(), None);
        assert_eq!(x.noted(pool), vec![10, 30]);
    });
}

#[test]
fn delete_pool_keeps_the_callers_reference_and_deletes_matching_resource_from_target_manager() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (_, def) = x.resource();
        let (r, _) = x.create(Some(m), Some(controller), Some(def), false);
        let (other_c, other) = x.controller_with_manager("Controller");
        // NATIVE_RESOURCE_POOL_GAPS.md section 2.2: `other` does not hold this resource -> no-op, `m` untouched.
        x.ret(
            "ResourcePoolManager.DeletePool",
            None,
            vec![Value::Object(Some(other)), x.ref_value(r)],
        );
        assert_eq!(slot(&x.w.vm.space, m, 0).unwrap(), r.data);
        // When `other` DOES hold a pool for the same resource, DeletePool(other, r) deletes `other`'s slot
        // and leaves `m` (PoolRef.PoolManager) untouched.
        let (r_other, _) = x.create(Some(other), Some(other_c), Some(def), false);
        assert_eq!(slot(&x.w.vm.space, other, 0).unwrap(), r_other.data);
        x.ret(
            "ResourcePoolManager.DeletePool",
            None,
            vec![Value::Object(Some(other)), x.ref_value(r)],
        );
        assert_eq!(slot(&x.w.vm.space, other, 0).unwrap(), None);
        assert_eq!(slot(&x.w.vm.space, m, 0).unwrap(), r.data, "PoolRef.PoolManager is not mutated");
        x.ret(
            "ResourcePoolManager.DeletePool",
            None,
            vec![Value::Object(Some(m)), x.ref_value(r)],
        );
        assert_eq!(slot(&x.w.vm.space, m, 0).unwrap(), None);
    });
}

#[test]
fn delete_all_pools_needs_authority_and_empties_every_slot_in_order() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let mut pools = Vec::new();
        for _ in 0..3 {
            let (_, def) = x.resource();
            pools.push(
                x.create(Some(m), Some(controller), Some(def), false)
                    .0
                    .data
                    .unwrap(),
            );
        }
        x.set(m, "Role", Value::Byte(1));
        x.ret(
            "ResourcePoolManager.DeleteAllPools",
            None,
            vec![Value::Object(Some(m))],
        );
        assert_eq!(
            pools_of(&x.w.vm.space, m).unwrap().len(),
            3,
            "no authority: nothing"
        );
        x.set(m, "Role", Value::Byte(3));
        x.ret(
            "ResourcePoolManager.DeleteAllPools",
            None,
            vec![Value::Object(Some(m))],
        );
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap(), vec![]);
        let shut: Vec<ObjRef> = x
            .notes
            .borrow()
            .iter()
            .filter(|(_, k)| *k == 30)
            .map(|&(o, _)| o)
            .collect();
        assert_eq!(shut, pools, "slot order");
    });
}

#[test]
fn the_resource_lookups_use_the_map_and_never_create() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (resource, def) = x.resource();
        let (unknown, _) = x.resource();
        let call = x
            .call(
                "ResourcePoolManager.GetResourcePoolForResourceDefinition",
                None,
                vec![
                    Value::Object(Some(m)),
                    Value::Object(None),
                    Value::Object(Some(resource)),
                ],
            )
            .unwrap();
        assert_eq!(x.read(&call.ret), PoolRef::INVALID);
        assert_eq!(
            x.ret(
                "ResourcePoolManager.HasResourcePoolForResourceDefinition",
                Some(m),
                vec![Value::Object(Some(resource))]
            ),
            Value::Bool(false)
        );
        let (r, _) = x.create(Some(m), Some(controller), Some(def), false);
        let call = x
            .call(
                "ResourcePoolManager.GetResourcePoolForResourceDefinition",
                None,
                vec![
                    Value::Object(Some(m)),
                    Value::Object(None),
                    Value::Object(Some(resource)),
                ],
            )
            .unwrap();
        assert_eq!(x.read(&call.ret), r);
        assert_eq!(
            x.ret(
                "ResourcePoolManager.HasResourcePoolForResourceDefinition",
                Some(m),
                vec![Value::Object(Some(resource))]
            ),
            Value::Bool(true)
        );
        assert_eq!(
            x.ret(
                "ResourcePoolManager.HasResourcePoolForResourceDefinition",
                Some(m),
                vec![Value::Object(Some(unknown))]
            ),
            Value::Bool(false)
        );
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap().len(), 1, "no creation");
    });
}

#[test]
fn the_controller_lookup_creates_from_the_resources_default_definition() {
    run(|| {
        let mut x = fx();
        let controller = x.new_obj("Controller");
        let (resource, def) = x.resource();
        // No manager and no create: invalid, nothing made.
        let call = x
            .call(
                "Controller.GetResourcePoolForResourceDefinition",
                Some(controller),
                vec![Value::Object(Some(resource)), Value::Bool(false)],
            )
            .unwrap();
        assert_eq!(x.read(&call.ret), PoolRef::INVALID);
        assert_eq!(
            x.get(controller, "ResourcePoolManager"),
            Value::Object(None)
        );
        // Omitted create is true: a manager and a pool from DefaultResourcePoolDefinition.
        let call = x
            .call(
                "Controller.GetResourcePoolForResourceDefinition",
                Some(controller),
                vec![Value::Object(Some(resource))],
            )
            .unwrap();
        let r = x.read(&call.ret);
        let Value::Object(Some(m)) = x.get(controller, "ResourcePoolManager") else {
            panic!("no manager")
        };
        assert_eq!((r.manager, r.index), (Some(m), 0));
        assert_eq!(
            x.get(r.data.unwrap(), "Definition"),
            Value::Object(Some(def))
        );
        // Found the second time, not made again.
        let again = x
            .call(
                "Controller.GetResourcePoolForResourceDefinition",
                Some(controller),
                vec![Value::Object(Some(resource))],
            )
            .unwrap();
        assert_eq!(x.read(&again.ret), r);
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap().len(), 1);
        // A controller driving a plain Vehicle (not WillowVehicle): vehicle fallback is skipped and creation runs on
        // the controller's manager (NATIVE_RESOURCE_POOL_GAPS.md section 3.3).
        let (other, other_def) = x.resource();
        let car = x.new_obj("Vehicle");
        x.set(controller, "Pawn", Value::Object(Some(car)));
        let veh_call = x
            .call(
                "Controller.GetResourcePoolForResourceDefinition",
                Some(controller),
                vec![Value::Object(Some(other))],
            )
            .unwrap();
        let r_other = x.read(&veh_call.ret);
        assert_eq!(r_other.manager, Some(m));
        assert_eq!(
            x.get(r_other.data.unwrap(), "Definition"),
            Value::Object(Some(other_def))
        );
    });
}

/// `controller_pool_preflight` mirrors `controller_pool`'s pre-write refusals, reading only
/// (`NATIVE_RESOURCE_POOL_GAPS.md` section 3.3: vehicle fallback is now settled, so neither a `Vehicle` nor a
/// `WillowVehicle` pawn refuses).
#[test]
fn the_controller_lookup_preflight_mirrors_its_pre_write_refusals() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (held, def) = x.resource();
        x.create(Some(m), Some(controller), Some(def), false);
        let (other, _) = x.resource();
        let car = x.new_obj("WillowVehicle");
        x.set(controller, "Pawn", Value::Object(Some(car)));
        let marks = |x: &Fx| (x.w.vm.space.heap.committed_writes(), x.w.vm.defs.load_transitions(), x.w.vm.space.names.len());
        let before = marks(&x);
        controller_pool_preflight(&x.w.vm, controller, Some(held)).unwrap();
        controller_pool_preflight(&x.w.vm, controller, Some(other)).unwrap();
        controller_pool_preflight(&x.w.vm, controller, None).unwrap();
        assert_eq!(marks(&x), before, "the preflight reads only");
        // The lookup agrees: the held pool is found, and the missing pool is created on the controller's manager.
        let found = controller_pool(x.vm(), controller, Some(held), true).unwrap();
        assert_eq!(found.manager, Some(m));
        let made = controller_pool(x.vm(), controller, Some(other), true).unwrap();
        assert_eq!(made.manager, Some(m));
        // On foot: clear, whatever the manager holds.
        let pawn = x.new_obj("Pawn");
        x.set(controller, "Pawn", Value::Object(Some(pawn)));
        controller_pool_preflight(&x.w.vm, controller, Some(other)).unwrap();
    });
}

/// Review r1 of #789: `controller_pool_value` through the real lookup with creation: a missing pool is made (from the
/// resource's default definition) and its `CurrentValue` read; an existing pool's value is read; without a manager and
/// without `create`, 0 and nothing made.
#[test]
fn the_controller_pool_value_reads_the_pool_and_makes_a_missing_one() {
    run(|| {
        let mut x = fx();
        let controller = x.new_obj("Controller");
        let (resource, def) = x.resource();
        assert_eq!(controller_pool_value(x.vm(), controller, resource, false).unwrap(), 0.0);
        assert_eq!(x.get(controller, "ResourcePoolManager"), Value::Object(None), "nothing made");
        let made = controller_pool_value(x.vm(), controller, resource, true).unwrap();
        let Value::Object(Some(m)) = x.get(controller, "ResourcePoolManager") else { panic!("no manager") };
        let pools = pools_of(&x.w.vm.space, m).unwrap();
        assert_eq!(pools.len(), 1, "a missing pool is made");
        let pool = pools[0].1;
        assert_eq!(x.get(pool, "Definition"), Value::Object(Some(def)));
        assert_eq!(made, x.f(pool, "CurrentValue"), "its CurrentValue");
        assert_eq!(made, 0.0, "a new pool's value is 0 in this fixture");
        x.setf(pool, "CurrentValue", 42.5);
        assert_eq!(controller_pool_value(x.vm(), controller, resource, true).unwrap(), 42.5);
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap().len(), 1, "found, not made again");
    });
}

// ---------------------------------------------------------------------------------------------------------------
// The pawn's health
// ---------------------------------------------------------------------------------------------------------------

/// A pawn with a controller that has a manager.
fn pawn(x: &mut Fx) -> (ObjRef, ObjRef, ObjRef) {
    let (controller, m) = x.controller_with_manager("Controller");
    let p = x.new_obj("Pawn");
    x.set(p, "Controller", Value::Object(Some(controller)));
    x.set(controller, "Pawn", Value::Object(Some(p)));
    let invalid = x.ref_value(PoolRef::INVALID);
    x.set(p, "HealthPool", invalid);
    (p, controller, m)
}

#[test]
fn without_a_pool_the_pawn_uses_its_plain_health_variables() {
    run(|| {
        let mut x = fx();
        let (p, _, _) = pawn(&mut x);
        x.setf(p, "HealthVar", 40.0);
        x.setf(p, "HealthMaxVar", 90.0);
        assert_eq!(x.ret("Pawn.GetHealth", Some(p), vec![]), Value::Float(40.0));
        assert_eq!(
            x.ret("Pawn.GetMaxHealth", Some(p), vec![]),
            Value::Float(90.0)
        );
        x.ret("Pawn.SetHealth", Some(p), vec![Value::Float(0.5)]);
        assert_eq!(x.f(p, "HealthVar"), 0.0, "0 <= v < 1 becomes 0");
        x.ret("Pawn.SetHealth", Some(p), vec![Value::Float(-3.0)]);
        assert_eq!(x.f(p, "HealthVar"), -3.0, "a negative value is kept");
        x.ret("Pawn.SetMaxHealth", Some(p), vec![Value::Float(70.0)]);
        assert_eq!(x.f(p, "HealthMaxVar"), 70.0);
    });
}

#[test]
fn set_health_pool_definition_makes_one_pool_and_the_health_natives_follow_it() {
    run(|| {
        let mut x = fx();
        let (p, controller, m) = pawn(&mut x);
        let (_, def) = x.resource();
        let call = x
            .call(
                "Pawn.SetHealthResourcePoolDefinition",
                Some(p),
                vec![Value::Object(Some(m)), Value::Object(Some(def))],
            )
            .unwrap();
        assert_eq!(call.outs[0], Value::Object(Some(m)));
        let r = x.read(&x.get(p, "HealthPool"));
        let pool = r.data.expect("a pool");
        assert_eq!((r.manager, r.index), (Some(m), 0));
        assert_eq!(
            x.get(pool, "AssociatedProvider"),
            Value::Object(Some(controller))
        );
        x.setf(pool, "MaxValue", 150.0);
        x.setf(pool, "MinValue", 0.0);
        x.set(pool, "bIsAuthoritative", Value::Bool(true));
        // Called again: no second pool; HealthMaxVar refreshed from the effective maximum.
        x.ret(
            "Pawn.SetHealthResourcePoolDefinition",
            Some(p),
            vec![Value::Object(Some(m)), Value::Object(Some(def))],
        );
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap().len(), 1);
        assert_eq!(x.f(p, "HealthMaxVar"), 150.0);

        x.setf(p, "HealthVar", 5.0);
        x.ret("Pawn.SetHealth", Some(p), vec![Value::Float(-3.0)]);
        assert_eq!(
            x.f(pool, "CurrentValue"),
            0.0,
            "the pool clamps to its minimum"
        );
        assert_eq!(
            x.f(p, "HealthVar"),
            5.0,
            "HealthVar is not written while the pool is valid"
        );
        x.ret("Pawn.SetHealth", Some(p), vec![Value::Float(99.0)]);
        assert_eq!(x.ret("Pawn.GetHealth", Some(p), vec![]), Value::Float(99.0));
        assert_eq!(
            x.ret("Pawn.GetMaxHealth", Some(p), vec![]),
            Value::Float(150.0)
        );
        x.ret("Pawn.SetMaxHealth", Some(p), vec![Value::Float(1.0)]);
        assert_eq!(
            x.ret("Pawn.GetMaxHealth", Some(p), vec![]),
            Value::Float(150.0),
            "SetMaxHealth never touches the pool"
        );

        // Deleting the pool by the pawn's reference: GetHealth falls back to HealthVar.
        let held = x.get(p, "HealthPool");
        x.call(
            "ResourcePoolManager.DeletePoolByReference",
            None,
            vec![held],
        )
        .unwrap();
        assert_eq!(x.ret("Pawn.GetHealth", Some(p), vec![]), Value::Float(5.0));
    });
}

#[test]
fn a_pawn_without_authority_gets_no_pool() {
    run(|| {
        let mut x = fx();
        let (p, _, m) = pawn(&mut x);
        x.set(p, "Role", Value::Byte(2));
        let (_, def) = x.resource();
        x.ret(
            "Pawn.SetHealthResourcePoolDefinition",
            Some(p),
            vec![Value::Object(Some(m)), Value::Object(Some(def))],
        );
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap(), vec![]);
        assert_eq!(x.read(&x.get(p, "HealthPool")), PoolRef::INVALID);
    });
}

// ---------------------------------------------------------------------------------------------------------------
// The engine query
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_resource_pool_query_finds_a_controllers_pool_through_the_controller_resolver_rule() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (resource, def) = x.resource();
        let resolver = x.new_obj("ControllerAttributeContextResolver");
        x.set(
            resource,
            "ResourceContextResolver",
            Value::Object(Some(resolver)),
        );
        let q = EngineQuery::ResourcePool { resource };
        // Authoritative manager with free slots and resident DefaultResourcePoolDefinition != None would enter mutable
        // CreatePool under NATIVE_RESOURCE_POOL_GAPS.md §3.2 -> write-free LayerAbsent.
        assert!(
            matches!(
                x.vm().engine_query(q, controller),
                Err(ow_attr::api::AttrError::NotYet(ref n))
                    if n.missing == ow_core::Missing::LayerAbsent("mutable world/pool creation inside EngineQuery::ResourcePool")
            ),
            "missing pool on authoritative manager with free slot and DefaultResourcePoolDefinition must refuse LayerAbsent"
        );
        let (r, _) = x.create(Some(m), Some(controller), Some(def), false);
        assert_eq!(x.vm().engine_query(q, controller).unwrap(), r.data);
        // The controller rule on another source (`ow-attr`'s, lane FIX-EQUIP-NATIVES): an actor whose instigator is
        // a pawn of this controller (a held weapon) finds the controller's pool; an object that is no actor has no
        // controller, so no pool.
        let p = x.new_obj("Pawn");
        x.set(p, "Controller", Value::Object(Some(controller)));
        let held = x.new_obj("Actor");
        x.set(held, "Instigator", Value::Object(Some(p)));
        assert_eq!(x.vm().engine_query(q, held).unwrap(), r.data);
        assert_eq!(x.vm().engine_query(q, def).unwrap(), None);
        // Another resolver class: not read.
        let pawn_resolver = x.new_obj("PawnAttributeContextResolver");
        x.set(
            resource,
            "ResourceContextResolver",
            Value::Object(Some(pawn_resolver)),
        );
        assert!(matches!(
            x.vm().engine_query(q, controller).unwrap_err(),
            ow_attr::api::AttrError::NotYet(_)
        ));
        // No resolver on the resource: no owner, no pool.
        x.set(resource, "ResourceContextResolver", Value::Object(None));
        assert_eq!(x.vm().engine_query(q, controller).unwrap(), None);
    });
}

// ---------------------------------------------------------------------------------------------------------------
// The rebase and the level-up
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn recalculate_base_values_runs_calculate_base_values_true_on_every_pool_in_slot_order() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let mut pools = Vec::new();
        for _ in 0..3 {
            let (_, def) = x.resource();
            pools.push(
                x.create(Some(m), Some(controller), Some(def), false)
                    .0
                    .data
                    .unwrap(),
            );
        }
        x.ret(
            "ResourcePoolManager.DeletePoolAtIndex",
            Some(m),
            vec![Value::Int(1)],
        );
        x.notes.borrow_mut().clear();
        x.ret(
            "ResourcePoolManager.RecalculateBaseValues",
            None,
            vec![Value::Object(Some(m))],
        );
        let seen = x.notes.borrow().clone();
        assert_eq!(
            seen,
            vec![
                (pools[0], 20),
                (pools[0], 21),
                (pools[2], 20),
                (pools[2], 21)
            ],
            "true each time, empty slot skipped"
        );
        x.notes.borrow_mut().clear();
        x.ret(
            "ResourcePoolManager.RecalculateBaseValues",
            None,
            vec![Value::Object(None)],
        );
        assert!(x.notes.borrow().is_empty(), "a None manager is skipped");
    });
}

#[test]
fn the_level_up_recalculation_rebases_every_pool_of_a_controller_without_a_pawn() {
    run(|| {
        let mut x = fx();
        for class in ["Controller", "WillowPlayerController"] {
            let (controller, m) = x.controller_with_manager(class);
            let (_, def) = x.resource();
            let pool = x
                .create(Some(m), Some(controller), Some(def), false)
                .0
                .data
                .unwrap();
            x.ret(
                &format!("{class}.RecalculateAttributeInitializedState"),
                Some(controller),
                vec![],
            );
            assert_eq!(x.noted(pool), vec![10, 20, 21], "{class}");
        }
        // No manager: nothing to rebase, no error.
        let bare = x.new_obj("Controller");
        let done = levelup::recalculate_attribute_initialized_state(x.vm(), bare).unwrap();
        assert_eq!(done.manager, None);
    });
}

#[test]
fn the_class_level_parts_check_their_declarations_in_off_and_are_skipped_in_reference() {
    run(|| {
        for mode in [ParityMode::Off, ParityMode::Reference] {
            let mut x = fx_mode(mode);
            let (controller, m) = x.controller_with_manager("WillowPlayerController");
            let (_, def) = x.resource();
            let pool = x
                .create(Some(m), Some(controller), Some(def), false)
                .0
                .data
                .unwrap();
            let p = x.new_obj("Pawn");
            let class_def = x.new_obj("WillowCharacterClassDefinition");
            let component = x.new_obj("Thing");
            x.set(controller, "Pawn", Value::Object(Some(p)));
            x.set(controller, "CharacterClass", Value::Object(Some(class_def)));
            let result = levelup::recalculate_attribute_initialized_state(x.vm(), controller);
            match mode {
                ParityMode::Off => {
                    // The class-level part is written since lane IMPL-LINKS-13-14 (mod `class_part` below); with
                    // the toy class's zero data the call goes on to the rebase.
                    result.unwrap();
                    assert_eq!(x.noted(pool), vec![10, 20, 21], "the rebase after the class-level part");
                    // A vehicle pawn skips the class part; the status part still applies with MyWillowPawn, and a
                    // `Thing` StatusEffectComp without the 10 resistance stack fields is a Script error (gaps §3.4).
                    let car = x.new_obj("Vehicle");
                    x.set(controller, "Pawn", Value::Object(Some(car)));
                    x.set(controller, "MyWillowPawn", Value::Object(Some(p)));
                    x.set(p, "StatusEffectComp", Value::Object(Some(component)));
                    let e = levelup::recalculate_attribute_initialized_state(x.vm(), controller)
                        .unwrap_err();
                    assert!(matches!(e, VmError::Script { .. }), "Thing StatusEffectComp must be Script error: {e:?}");
                    // A plain CharacterClassDefinition: the status part does not apply either.
                    let plain = x.new_obj("CharacterClassDefinition");
                    x.set(controller, "CharacterClass", Value::Object(Some(plain)));
                    let done = levelup::recalculate_attribute_initialized_state(x.vm(), controller)
                        .unwrap();
                    assert!(!done.class_parts_skipped);
                    assert_eq!(x.noted(pool), vec![10, 20, 21, 20, 21]);
                }
                _ => {
                    let done: Recalculated = result.unwrap();
                    assert!(done.class_parts_skipped);
                    assert_eq!(x.noted(pool), vec![10, 20, 21]);
                }
            }
        }
    });
}

/// The `WillowMind` override (NATIVE_MIND_ROUTE.md section 3; decision 2026-11-19-32), Off: with an `AIClass` and a
/// `MyWillowPawn` its own part needs an evaluation context the note does not name, so `NotYet` before the rebase;
/// without them, and with no game info (no skill refresh), the shared controller part rebases the pools. Reference has
/// no stand-in and stays `NotYet`.
#[test]
fn a_willow_minds_recalculation_runs_the_settled_parts() {
    run(|| {
        let mut x = fx();
        let (mind, m) = x.controller_with_manager("WillowMind");
        let (_, def) = x.resource();
        let pool = x.create(Some(m), Some(mind), Some(def), false).0.data.unwrap();
        let recalc = |x: &mut Fx, mind| x.call("Controller.RecalculateAttributeInitializedState", Some(mind), vec![]);
        recalc(&mut x, mind).unwrap();
        assert_eq!(x.noted(pool), vec![10, 20, 21], "no class, no pawn: the controller part rebased the pool");
        let (class, pawn) = (x.new_obj("CharacterClassDefinition"), x.new_obj("Pawn"));
        x.set(mind, "AIClass", Value::Object(Some(class)));
        x.set(mind, "MyWillowPawn", Value::Object(Some(pawn)));
        // The mind part's rule (lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC; it was this test's NotRead): the class's
        // init data (all zero here) are evaluated after the rebase (`mind_part` tests the values).
        recalc(&mut x, mind).unwrap();
        assert_eq!(x.noted(pool), vec![10, 20, 21, 20, 21], "the controller part rebased the pool again");
        let mut r = fx_mode(ParityMode::Reference);
        let (mind, _) = r.controller_with_manager("WillowMind");
        let e = r.call("Controller.RecalculateAttributeInitializedState", Some(mind), vec![]).unwrap_err();
        assert!(matches!(vm_missing(e), Missing::NotPorted), "Reference has no stand-in");
    });
}

#[test]
fn every_registered_key_is_a_native_of_the_invented_package() {
    run(|| {
        let mut x = fx();
        for key in NATIVE_KEYS.iter().chain(levelup::NATIVE_KEYS.iter()) {
            assert!(x.vm().has_native(key), "{key}");
        }
        let _ = x.wi;
    });
}

// ---------------------------------------------------------------------------------------------------------------
// The installed game (local only; AGENTS.md rule 1: the output stays under ignored local/)
// ---------------------------------------------------------------------------------------------------------------

/// Maya's health pool at levels 1 to 80 through the installed script `CalculateBaseValues(true)`, the real evaluator
/// and `RecalculateAttributeInitializedState`, against the recorded `max(20, 80 x 1.13^L)` (NATIVE_PROGRESSION.md
/// section 4; W3-ATTREVAL found the evaluator bit-identical to it) and the three live values of
/// NATIVE_LEVEL_UP_ATTRIBUTES.md section 7. Also the follow rule on the same pool: a pool that is not full keeps its
/// current value, a full one follows the new maximum. Runs only with `OW_COOKED` set to the installed
/// `CookedPCConsole` folder (`cargo test -p ow-world -- --ignored installed_game`), in `ParityMode::Reference`
/// because the pool's creation script reaches `ResetIdleTimer` (module documentation). Writes
/// `local/p2/w5-pools/health_1_80.txt`.
#[test]
#[ignore = "needs the installed game (OW_COOKED)"]
fn installed_game_maya_health_pool_levels_1_to_80() {
    let Some(cooked) = std::env::var_os("OW_COOKED") else {
        eprintln!("OW_COOKED is not set: skipped");
        return;
    };
    run(move || {
        use std::fmt::Write as _;
        let mode = ParityMode::Reference;
        let defs = DefStore::open(
            PathBuf::from(&cooked),
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            mode,
        );
        let mut w = World::new(vm, BalanceState::new(snapshot()), &[&natives_core::Pack]).unwrap();
        let vm = &mut w.vm;
        let make = |vm: &mut Vm, path: &str| {
            let c = vm.find_class(path).unwrap();
            ow_vm::interp::instantiate_from_defaults(vm, c).unwrap()
        };
        let wi = make(vm, "Engine.WorldInfo");
        w.actors().borrow_mut().place_world_info(wi).unwrap();
        let vm = &mut w.vm;
        let controller = make(vm, "WillowGame.WillowPlayerController");
        let pri = make(vm, "WillowGame.WillowPlayerReplicationInfo");
        let manager = make(vm, "Engine.ResourcePoolManager");
        for o in [controller, manager] {
            set_field(&mut vm.space, o, "Role", Value::Byte(3)).unwrap();
        }
        set_field(
            &mut vm.space,
            controller,
            "PlayerReplicationInfo",
            Value::Object(Some(pri)),
        )
        .unwrap();
        set_field(
            &mut vm.space,
            manager,
            "Owner",
            Value::Object(Some(controller)),
        )
        .unwrap();
        set_field(
            &mut vm.space,
            controller,
            "ResourcePoolManager",
            Value::Object(Some(manager)),
        )
        .unwrap();
        let path = ow_core::ObjectPath::parse("D_Resourcepools.PlayerPools.HealthPool").unwrap();
        let def = vm
            .defs
            .find(&mut vm.space, &path)
            .unwrap()
            .expect("the health pool definition");
        let made = create_pool(vm, Some(manager), Some(controller), Some(def), false).unwrap();
        let pool = made.reference.data.expect("the health pool");
        let level_prop = vm
            .space
            .prop(vm.space.heap.get(pri).unwrap().class, "ExpLevel")
            .unwrap();
        let level_kind = vm.space.classes.decl(level_prop).unwrap().kind.clone();
        let f = |vm: &Vm, name: &str| float(&vm.space, pool, name).unwrap();
        let mut out = String::new();
        let (mut bit_equal, mut follow_ok) = (0, 0);
        writeln!(out, "# AI-assisted (Claude Code). W5-POOLS, local only. level base max current_before current_after expected bits_equal rule").unwrap();
        for level in 1u8..=80 {
            let v = match level_kind {
                PropKind::Byte { .. } | PropKind::ByteAttribute { .. } => Value::Byte(level),
                _ => Value::Int(i32::from(level)),
            };
            set_field(&mut vm.space, pri, "ExpLevel", v).unwrap();
            // Odd levels start from half the old maximum (not full), even ones from a full pool.
            let old_max = f(vm, "MaxValue");
            let full = level % 2 == 0;
            let start = if full { old_max } else { old_max / 2.0 };
            set_field(&mut vm.space, pool, "CurrentValue", Value::Float(start)).unwrap();
            update_last_values(&mut vm.space, pool).unwrap();
            levelup::recalculate_attribute_initialized_state(vm, controller).unwrap();
            let (base, max, current) = (
                f(vm, "MaxValueBaseValue"),
                f(vm, "MaxValue"),
                f(vm, "CurrentValue"),
            );
            let expected = (80.0f32 * ow_core::num::pow_f32(1.13, f32::from(level))).max(20.0);
            let same = base.to_bits() == expected.to_bits() && max.to_bits() == base.to_bits();
            let rule = if full {
                current.to_bits() == max.to_bits()
            } else {
                current.to_bits() == start.to_bits()
            };
            bit_equal += usize::from(same);
            follow_ok += usize::from(rule);
            writeln!(
                out,
                "{level} {} {} {} {} {} {same} {rule}",
                ow_core::fmt::fmt_g(f64::from(base), 9),
                ow_core::fmt::fmt_g(f64::from(max), 9),
                ow_core::fmt::fmt_g(f64::from(start), 9),
                ow_core::fmt::fmt_g(f64::from(current), 9),
                ow_core::fmt::fmt_g(f64::from(expected), 9),
            )
            .unwrap();
            if let Some(&(_, live)) = [(8u8, 212.6755f64), (9, 240.3233), (10, 271.5654)]
                .iter()
                .find(|(l, _)| *l == level)
            {
                assert!(
                    (f64::from(base) - live).abs() <= 0.5e-4,
                    "L{level}: {base} vs live {live}"
                );
            }
        }
        writeln!(
            out,
            "# bit-equal {bit_equal}/80, follow rule {follow_ok}/80"
        )
        .unwrap();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/w5-pools");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("health_1_80.txt"), &out).unwrap();
        assert_eq!((bit_equal, follow_ok), (80, 80), "{out}");
    });
}

/// The pool class of every installed `ResourcePoolDefinition`'s resource (`DefaultResourcePoolClass`), for the
/// subclass-hook rule of `set_current`. Local only: writes `local/p2/w5-pools/pool_classes.txt`.
#[test]
#[ignore = "needs the installed game (OW_COOKED)"]
fn installed_game_pool_classes() {
    let Some(cooked) = std::env::var_os("OW_COOKED") else {
        eprintln!("OW_COOKED is not set: skipped");
        return;
    };
    run(move || {
        use std::fmt::Write as _;
        let mode = ParityMode::Off;
        let mut defs = DefStore::open(
            PathBuf::from(&cooked),
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let paths = defs
            .exports_of_class("Engine.ResourcePoolDefinition")
            .unwrap();
        let mut out = String::new();
        writeln!(
            out,
            "# AI-assisted (Claude Code). W5-POOLS, local only. definition resource pool_class"
        )
        .unwrap();
        for path in paths {
            let Ok(Some(def)) = defs.find(&mut space, &path) else {
                writeln!(out, "{} (not loaded)", path.as_str()).unwrap();
                continue;
            };
            let resource = object(&space, def, "Resource").ok().flatten();
            let (res_path, class) = match resource {
                Some(r) => {
                    defs.ensure_loaded(&mut space, r).unwrap();
                    let c = match field(&space, r, "DefaultResourcePoolClass") {
                        Ok(Value::Class(Some(c))) => space
                            .classes
                            .get_layout(c)
                            .map(|l| l.path().as_str().to_string())
                            .unwrap_or_default(),
                        other => format!("{other:?}"),
                    };
                    let resolver = match field(&space, r, "ResourceContextResolver") {
                        Ok(Value::Object(Some(o))) => ow_attr::eval::class_path(&space, o),
                        Ok(Value::Object(None)) => "None".to_string(),
                        other => format!("{other:?}"),
                    };
                    (
                        ow_attr::eval::class_path(&space, r) + " " + &object_path_of(&space, r),
                        c + " resolver=" + &resolver,
                    )
                }
                None => ("None".to_string(), "-".to_string()),
            };
            writeln!(out, "{} {res_path} {class}", path.as_str()).unwrap();
        }
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/w5-pools");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("pool_classes.txt"), &out).unwrap();
    });
}

fn object_path_of(space: &ObjectSpace, o: ObjRef) -> String {
    space
        .heap
        .get(o)
        .map(|x| space.names.text(x.name).into_owned())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------
// Review r1 of PR #329
// ---------------------------------------------------------------------------------------------------------------

/// Review r2 of #444: a refusal inside `InitializeAuthoritative` keeps the rollback under Reference (the slot emptied
/// again, the GUID counter restored, the error unchanged) and is terminal in Off (the slot kept, the GUID spent).
#[test]
fn a_creation_refusal_rolls_back_under_reference_and_is_terminal_in_off() {
    run(|| {
        for mode in [ParityMode::Reference, ParityMode::Off] {
            let mut x = fx_mode(mode);
            let (controller, m) = x.controller_with_manager("Controller");
            let (_, def) = x.resource_with("RefusingPool");
            let e = x
                .call(
                    "ResourcePoolManager.CreatePool",
                    None,
                    vec![
                        Value::Object(Some(m)),
                        Value::Object(Some(controller)),
                        Value::Object(Some(def)),
                        Value::Bool(false),
                    ],
                )
                .unwrap_err();
            let slots = pools_of(&x.w.vm.space, m).unwrap().len();
            if mode == ParityMode::Reference {
                assert!(!e.to_string().contains("partial writes"), "{e}");
                assert_eq!(slots, 0, "Reference: the slot is emptied again");
                assert_eq!(x.get(m, "NextPoolGUID"), Value::Byte(0), "Reference: the GUID counter is restored");
            } else {
                assert_eq!(slots, 1, "Off: the slot keeps the new pool");
                assert_eq!(x.get(m, "NextPoolGUID"), Value::Byte(1), "Off: the GUID stays spent");
            }
        }
    });
}

/// Review r1 of #444 (the hub's ruling, which replaced the rollback of review r1 of #329): an Off refusal inside
/// `InitializeAuthoritative` is terminal. Its kind is kept and its text starts "stopped after partial writes"; the slot
/// keeps the new pool, the GUID stays spent, and no map entry is made.
#[test]
fn an_off_mode_refusal_inside_initialize_authoritative_is_terminal() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        let (resource, def) = x.resource_with("TimedPool");
        let e = x
            .call(
                "ResourcePoolManager.CreatePool",
                None,
                vec![
                    Value::Object(Some(m)),
                    Value::Object(Some(controller)),
                    Value::Object(Some(def)),
                    Value::Bool(false),
                ],
            )
            .unwrap_err();
        assert!(e.to_string().contains("stopped after partial writes: "), "{e}");
        assert!(
            matches!(vm_missing(e), Missing::NotRead),
            "ResetIdleTimer is not read"
        );
        assert_eq!(pools_of(&x.w.vm.space, m).unwrap().len(), 1, "the slot keeps the new pool");
        assert_eq!(x.get(m, "NextPoolGUID"), Value::Byte(1), "the GUID stays spent");
        assert_eq!(
            x.w.vm
                .service::<PoolMaps>()
                .unwrap()
                .borrow()
                .slot(m, resource),
            None,
            "no map entry"
        );
        // Reference mode: the C++ stamp, and the pool is made.
        let mut r = fx_mode(ParityMode::Reference);
        let (controller, m) = r.controller_with_manager("Controller");
        let (_, def) = r.resource_with("TimedPool");
        let (made, _) = r.create(Some(m), Some(controller), Some(def), false);
        let pool = made.data.expect("made");
        assert_eq!(r.noted(pool), vec![11]);
        assert_eq!(r.f(pool, "PoolIdleDelayStartTime"), 12.5);
    });
}

#[test]
fn only_shield_requires_reset_idle_handler_for_current_value_hook() {
    run(|| {
        let mut x = fx();
        // NATIVE_RESOURCE_POOL_GAPS.md section 1.1: complete 5-class census; only ShieldResourcePool has a non-empty
        // hook (which requires ResetIdleTimerOff in Off mode).
        for (class, refused) in [
            ("ExperienceResourcePool", false),
            ("AmmoResourcePool", false),
            ("OddResourcePool", false),
            ("HealthResourcePool", false),
            ("ShieldResourcePool", true),
            ("ResourcePool", false),
        ] {
            let pool = x.pool(class);
            x.setf(pool, "MaxValue", 50.0);
            let r = x.call(
                "ResourcePool.SetCurrentValue",
                Some(pool),
                vec![Value::Float(5.0)],
            );
            assert_eq!(r.is_err(), refused, "{class}");
            let want = if refused { 0.0 } else { 5.0 };
            assert_eq!(x.f(pool, "CurrentValue"), want, "{class}");
        }
    });
}

#[test]
fn set_current_value_of_nan_gives_the_minimum_as_the_c_comparison_does() {
    run(|| {
        let mut x = fx();
        let pool = x.pool("ResourcePool");
        x.setf(pool, "MinValue", 3.0);
        x.setf(pool, "MaxValue", 50.0);
        x.ret(
            "ResourcePool.SetCurrentValue",
            Some(pool),
            vec![Value::Float(f32::NAN)],
        );
        assert_eq!(x.f(pool, "CurrentValue"), 3.0);
    });
}

#[test]
fn set_health_refuses_an_uninstalled_shield_hook_before_it_writes_the_pawns_cache() {
    run(|| {
        let mut x = fx();
        let (p, _, m) = pawn(&mut x);
        // An authoritative shield pool in slot 0 with GUID 0, without ResetIdleTimerOff installed, and an uncached
        // reference to it on the pawn.
        let shield = x.pool("ShieldResourcePool");
        let slots = prop_of(&x.w.vm.space, m, "ResourcePools").unwrap();
        x.vm()
            .space
            .write(
                m,
                ow_object::ids::PropAddr::element(slots, 0),
                Value::Object(Some(shield)),
            )
            .unwrap();
        let bare = x.ref_value(PoolRef::new(Some(m), 0, 0, None));
        x.set(p, "HealthPool", bare.clone());
        let e = x
            .call("Pawn.SetHealth", Some(p), vec![Value::Float(10.0)])
            .unwrap_err();
        assert!(matches!(vm_missing(e), Missing::NotRead));
        assert_eq!(x.get(p, "HealthPool"), bare, "the cache is not written");
    });
}

#[test]
fn controller_lookup_with_no_manager_and_no_create_skips_vehicle_fallback() {
    run(|| {
        let mut x = fx();
        let controller = x.new_obj("Controller");
        let veh = x.new_obj("WillowVehicle");
        let vmgr = x.new_obj("ResourcePoolManager");
        x.set(vmgr, "Role", Value::Byte(3));
        x.set(vmgr, "Owner", Value::Object(Some(veh)));
        x.set(veh, "ResourcePoolManager", Value::Object(Some(vmgr)));
        x.set(controller, "Pawn", Value::Object(Some(veh)));
        let (resource, def) = x.resource();
        x.create(Some(vmgr), Some(veh), Some(def), false);
        // NATIVE_RESOURCE_POOL_GAPS.md section 3.3: Mgr == None && !bCreate returns invalid immediately without
        // inspecting the vehicle or spawning a manager.
        let before = x.w.actors().borrow().list().len();
        let call = x
            .call(
                "Controller.GetResourcePoolForResourceDefinition",
                Some(controller),
                vec![Value::Object(Some(resource)), Value::Bool(false)],
            )
            .unwrap();
        assert_eq!(x.read(&call.ret), PoolRef::INVALID);
        assert_eq!(
            x.get(controller, "ResourcePoolManager"),
            Value::Object(None)
        );
        assert_eq!(x.w.actors().borrow().list().len(), before, "nothing spawned");
    });
}

#[test]
fn the_too_many_pools_line_names_the_definition_path_and_the_owner() {
    run(|| {
        let mut x = fx();
        let (controller, m) = x.controller_with_manager("Controller");
        for _ in 0..16 {
            let (_, def) = x.resource();
            x.create(Some(m), Some(controller), Some(def), false);
        }
        let (_, def) = x.resource();
        x.create(Some(m), Some(controller), Some(def), false);
        let line = x.w.vm.log.last().unwrap().clone();
        let def_path = object_path(&x.w.vm.space, def);
        let owner_path = object_path(&x.w.vm.space, controller);
        assert_eq!(
            line,
            format!("Too many ResourcePools: {def_path} (owner {owner_path})")
        );
    });
}

#[test]
fn reference_mode_reads_no_class_level_condition() {
    run(|| {
        let mut r = fx_mode(ParityMode::Reference);
        let controller = r.new_obj("BareController");
        let m = r.new_obj("ResourcePoolManager");
        r.set(m, "Owner", Value::Object(Some(controller)));
        r.set(controller, "ResourcePoolManager", Value::Object(Some(m)));
        let (_, def) = r.resource();
        let pool = r
            .create(Some(m), Some(controller), Some(def), false)
            .0
            .data
            .unwrap();
        let done = levelup::recalculate_attribute_initialized_state(r.vm(), controller).unwrap();
        assert!(done.class_parts_skipped);
        assert_eq!(r.noted(pool), vec![10, 20, 21]);
        // Off mode reads them, and this class declares none: a typed error, not a guess.
        let mut x = fx();
        let controller = x.new_obj("BareController");
        assert!(levelup::recalculate_attribute_initialized_state(x.vm(), controller).is_err());
    });
}

// ---------------------------------------------------------------------------------------------------------------
// Review r2 of PR #329
// ---------------------------------------------------------------------------------------------------------------

/// The live (not destroyed) `ResourcePoolManager` objects: a destroyed actor leaves the level list and the live set.
fn live_managers(x: &mut Fx) -> usize {
    let c = x.vm().find_class("Engine.ResourcePoolManager").unwrap();
    x.w.vm.space.live(c).count()
}

#[test]
fn a_refused_create_pool_destroys_the_manager_it_spawned() {
    run(|| {
        let mut x = fx();
        let controller = x.new_obj("Controller");
        assert_eq!(live_managers(&mut x), 0);
        let (_, def) = x.resource_with("TimedPool");
        let e = x
            .call(
                "ResourcePoolManager.CreatePool",
                None,
                vec![
                    Value::Object(None),
                    Value::Object(Some(controller)),
                    Value::Object(Some(def)),
                    Value::Bool(false),
                ],
            )
            .unwrap_err();
        assert!(matches!(vm_missing(e), Missing::NotRead));
        assert_eq!(live_managers(&mut x), 0, "the spawned manager is destroyed again");
        // The same call with a pool class that initialises keeps its spawned manager.
        let (_, ok_def) = x.resource();
        let (r, mgr) = x.create(None, Some(controller), Some(ok_def), false);
        assert!(r.data.is_some() && mgr.is_some());
        assert_eq!(live_managers(&mut x), 1);
        // A manager the caller gave is kept.
        let (controller, m) = x.controller_with_manager("Controller");
        let (_, def) = x.resource_with("TimedPool");
        assert!(
            x.call(
                "ResourcePoolManager.CreatePool",
                None,
                vec![
                    Value::Object(Some(m)),
                    Value::Object(Some(controller)),
                    Value::Object(Some(def)),
                    Value::Bool(false)
                ]
            )
            .is_err()
        );
        assert!(!crate::actors::is_destroyed(&x.w.vm.space, m).unwrap());
    });
}

#[test]
fn a_refused_controller_lookup_leaves_the_controller_as_it_was() {
    run(|| {
        let mut x = fx();
        let controller = x.new_obj("Controller");
        let (resource, _) = x.resource_with("TimedPool");
        let e = x
            .call(
                "Controller.GetResourcePoolForResourceDefinition",
                Some(controller),
                vec![Value::Object(Some(resource))],
            )
            .unwrap_err();
        assert!(matches!(vm_missing(e), Missing::NotRead));
        assert_eq!(
            x.get(controller, "ResourcePoolManager"),
            Value::Object(None),
            "never written"
        );
        assert_eq!(live_managers(&mut x), 0, "the spawned manager is destroyed");
    });
}

// ---------------------------------------------------------------------------------------------------------------
// The WillowMind override's own part and the spawn's balance step (lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC;
// NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md section 6, tests 5, 6 and 8)
// ---------------------------------------------------------------------------------------------------------------

mod mind_part {
    use super::*;

    /// A mind with an `AIClass` whose init data are the constants `k` (commerce `k`, resistance i `k + i + 1`) and a
    /// pawn, with a status component when `status`; the mind's pool made, so the controller part has a pool to rebase.
    pub(super) fn mind(x: &mut Fx, k: f32, status: bool) -> (ObjRef, ObjRef, Option<ObjRef>, ObjRef) {
        let (mind, m) = x.controller_with_manager("WillowMind");
        let (_, def) = x.resource();
        let pool = x.create(Some(m), Some(mind), Some(def), false).0.data.unwrap();
        let class = x.new_obj("CharacterClassDefinition");
        let pawn = x.new_obj("Pawn");
        let data = |x: &mut Fx, v: f32| {
            let vm = x.vm();
            let class_id = vm.space.heap.get(class).unwrap().class;
            let p = vm.space.prop(class_id, "BaseCommerceMarkup").unwrap();
            let mut s = vm.space.read(class, PropAddr::scalar(p)).unwrap().clone();
            let st = s.struct_mut().unwrap();
            let layout = vm.space.classes.struct_layout(st.ty).unwrap().clone();
            for (f, val) in [("BaseValueConstant", v), ("BaseValueScaleConstant", 1.0)] {
                let (i, _) = layout.field(vm.space.names.find(f).unwrap()).unwrap();
                st.fields[i as usize] = Value::Float(val);
            }
            s
        };
        let commerce = data(x, k);
        x.set(class, "BaseCommerceMarkup", commerce);
        for (i, n) in levelup::RESISTANCES.iter().enumerate() {
            let v = data(x, k + i as f32 + 1.0);
            x.set(class, &format!("Base{n}ResistanceModifier"), v);
        }
        let component = status.then(|| x.new_obj("StatusEffectsComponent"));
        x.set(pawn, "StatusEffectComp", Value::Object(component));
        x.set(mind, "AIClass", Value::Object(Some(class)));
        x.set(mind, "MyWillowPawn", Value::Object(Some(pawn)));
        (mind, pawn, component, pool)
    }

    fn recalc(x: &mut Fx, mind: ObjRef) -> Result<(), VmError> {
        x.call("WillowMind.RecalculateAttributeInitializedState", Some(mind), vec![]).map(|_| ())
    }

    // Tests 6 and 8: through the WillowMind key, the controller part's rebase and then the mind part: CommerceMarkup
    // and the ten resistances (each base, its value recomputed from an empty stack) from constant init data.
    #[test]
    fn the_mind_part_writes_the_markup_and_the_resistances_after_the_rebase() {
        run(|| {
            let mut x = fx();
            let (mind, pawn, component, pool) = mind(&mut x, 1.5, true);
            recalc(&mut x, mind).unwrap();
            assert_eq!(x.noted(pool), vec![10, 20, 21], "the controller part rebased the pool");
            assert_eq!(x.get(pawn, "CommerceMarkup"), Value::Float(1.5));
            let c = component.unwrap();
            for (i, n) in levelup::RESISTANCES.iter().enumerate() {
                let want = Value::Float(1.5 + i as f32 + 1.0);
                assert_eq!(x.get(c, &format!("{n}ResistanceModifierBaseValue")), want, "{n} base");
                assert_eq!(x.get(c, &format!("{n}ResistanceModifier")), want, "{n} value");
            }
        });
    }

    // Test 6: no StatusEffectComp, only CommerceMarkup.
    #[test]
    fn without_a_status_component_only_the_markup() {
        run(|| {
            let mut x = fx();
            let (mind, pawn, _, _) = mind(&mut x, 2.0, false);
            recalc(&mut x, mind).unwrap();
            assert_eq!(x.get(pawn, "CommerceMarkup"), Value::Float(2.0));
        });
    }

    // Test 6: an init-data definition the store has not loaded is NotRead, and a mistyped field a script error, both
    // before any write (the pool not rebased).
    #[test]
    fn an_unloaded_definition_or_a_mistyped_field_refuses_before_any_write() {
        run(|| {
            let mut x = fx();
            let (mind, pawn, _, pool) = mind(&mut x, 1.0, true);
            let rebased = x.noted(pool);
            let class = match x.get(mind, "AIClass") {
                Value::Object(Some(c)) => c,
                other => panic!("{other:?}"),
            };
            // A stand-in without its slots (a class with fields), as an unloaded definition reads.
            let with_fields = x.vm().find_class("Engine.CharacterClassDefinition").unwrap();
            let lazy = x
                .vm()
                .space
                .alloc_stand_in(with_fields, "Lazy", ow_object::heap::Origin::Default { class: with_fields })
                .unwrap();
            let mut data = x.get(class, "BaseCommerceMarkup");
            {
                let vm = x.vm();
                let st = data.struct_mut().unwrap();
                let layout = vm.space.classes.struct_layout(st.ty).unwrap().clone();
                let (i, _) = layout.field(vm.space.names.find("InitializationDefinition").unwrap()).unwrap();
                st.fields[i as usize] = Value::Object(Some(lazy));
            }
            x.set(class, "BaseCommerceMarkup", data);
            let before = x.vm().space.heap.committed_writes();
            let e = recalc(&mut x, mind).unwrap_err();
            match &e {
                VmError::NotYet(n) => assert_eq!((n.missing.clone(), n.what.as_ref()), (Missing::NotPorted, levelup::MIND_NOT_LOADED)),
                other => panic!("{other:?}"),
            }
            assert_eq!(x.vm().space.heap.committed_writes(), before, "nothing written");
            assert_eq!(x.noted(pool), rebased, "refused before the rebase");
            assert_eq!(x.get(pawn, "CommerceMarkup"), Value::Float(0.0));
            // A mistyped field: a pawn whose StatusEffectComp is a Thing (no resistance fields) is a script error.
            let (mind2, pawn, _, pool) = super::mind_part::mind(&mut x, 1.0, true);
            let mind = mind2;
            let thing = x.new_obj("Thing");
            x.set(pawn, "StatusEffectComp", Value::Object(Some(thing)));
            let rebased = x.noted(pool);
            let e = recalc(&mut x, mind).unwrap_err();
            assert!(matches!(&e, VmError::Script { .. }), "{e:?}");
            assert_eq!(x.noted(pool), rebased, "refused before the rebase");
            assert_eq!(x.get(pawn, "CommerceMarkup"), Value::Float(0.0));
        });
    }

    // Test 5: the spawn's balance step runs first, with the recorded balance and -1; a recorded refusal is NotRead with
    // nothing written.
    #[test]
    fn the_balance_step_runs_before_the_recalculation() {
        run(|| {
            let mut x = fx();
            let calls: Rc<RefCell<Vec<(Value, Value)>>> = Rc::new(RefCell::new(Vec::new()));
            let seen = calls.clone();
            x.vm()
                .register_native(
                    "Pawn.InitializeBalanceDefinitionState(object,int)",
                    Rc::new(move |c: &mut NativeCall<'_>| {
                        seen.borrow_mut().push((c.arg(0)?.clone(), c.arg(1)?.clone()));
                        Ok(Value::None)
                    }),
                )
                .unwrap();
            let (mind, pawn, _, pool) = mind(&mut x, 1.0, false);
            let rebased = x.noted(pool);
            crate::spawn_balance::record(x.vm(), pawn, Err("the spawn's pawn balance: none (an invented refusal)".into()))
                .unwrap();
            let before = x.vm().space.heap.committed_writes();
            let e = recalc(&mut x, mind).unwrap_err();
            let VmError::NotYet(n) = &e else { panic!("{e:?}") };
            assert_eq!(
                (n.missing.clone(), n.what.as_ref()),
                (
                    Missing::LayerAbsent(crate::spawn_balance::FACTORY_LAYER),
                    "the spawn's pawn balance: none (an invented refusal)"
                )
            );
            assert_eq!(x.vm().space.heap.committed_writes(), before);
            assert_eq!(x.noted(pool), rebased);
            let balance = x.new_obj("Thing");
            crate::spawn_balance::record(x.vm(), pawn, Ok(balance)).unwrap();
            recalc(&mut x, mind).unwrap();
            assert_eq!(*calls.borrow(), vec![(Value::Object(Some(balance)), Value::Int(-1))]);
            assert_eq!(crate::spawn_balance::pending(x.vm(), pawn).unwrap(), None, "the record is spent");
            recalc(&mut x, mind).unwrap();
            assert_eq!(calls.borrow().len(), 1, "once");
        });
    }
}

/// An invented `WillowGame` (review of #792, item 1): the game info the mind's skill refresh asks for its manager.
fn willow_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let game = t.class("WillowGameInfo", object);
    native(&mut t, game, "GetSkillManager", &[], Some(("Object", object)), NATIVE);
    t.p.build()
}

mod mind_order {
    use super::*;

    /// Review of #792, item 1 (the note's test 6, the order): the skill refresh's `GetSkillManager` before the pool's
    /// rebase, the rebase before the mind part (`CommerceMarkup` still unwritten while the pool notes), then the mind
    /// part.
    #[test]
    fn the_skill_refresh_then_the_rebase_then_the_mind_part() {
        run(|| {
            let mut x = fx();
            let (mind, pawn, _, _) = super::mind_part::mind(&mut x, 1.5, false);
            let game = x.new_obj_in("WillowGame.WillowGameInfo");
            let wi = x.wi;
            x.set(wi, "Game", Value::Object(Some(game)));
            x.set(mind, "WorldInfo", Value::Object(Some(wi)));
            let traced = x.trace.clone();
            x.vm()
                .register_native(
                    "WillowGameInfo.GetSkillManager()",
                    Rc::new(move |_c: &mut NativeCall<'_>| {
                        traced.borrow_mut().push("skill".to_string());
                        Ok(Value::Object(None))
                    }),
                )
                .unwrap();
            *x.watch.borrow_mut() = Some((pawn, "CommerceMarkup".to_string()));
            x.call("WillowMind.RecalculateAttributeInitializedState", Some(mind), vec![]).unwrap();
            let trace = x.trace.borrow().clone();
            assert_eq!(trace.first().map(String::as_str), Some("skill"), "{trace:?}");
            assert!(trace.len() > 1, "the rebase noted: {trace:?}");
            assert!(trace[1..].iter().all(|l| l.ends_with("CommerceMarkup Float(0.0)")), "{trace:?}");
            assert_eq!(x.get(pawn, "CommerceMarkup"), Value::Float(1.5), "the mind part last");
        });
    }

    /// Review of #792, item 6: a recorded balance the store has not loaded (a stand-in without its slots) is the step's
    /// `NotRead`, with nothing written.
    #[test]
    fn an_unloaded_balance_is_not_read() {
        run(|| {
            let mut x = fx();
            let (mind, pawn, _, _) = super::mind_part::mind(&mut x, 1.0, false);
            let c = x.vm().find_class("Engine.CharacterClassDefinition").unwrap();
            let lazy = x.vm().space.alloc_stand_in(c, "Lazy", ow_object::heap::Origin::Default { class: c }).unwrap();
            crate::spawn_balance::record(x.vm(), pawn, Ok(lazy)).unwrap();
            let before = x.vm().space.heap.committed_writes();
            let e = x.call("WillowMind.RecalculateAttributeInitializedState", Some(mind), vec![]).unwrap_err();
            let VmError::NotYet(n) = &e else { panic!("{e:?}") };
            assert_eq!((n.missing.clone(), n.what.as_ref()), (Missing::NotPorted, crate::spawn_balance::NOT_LOADED));
            assert_eq!(x.vm().space.heap.committed_writes(), before, "nothing written");
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The class-level part (lane IMPL-LINKS-13-14; NATIVE_LINKS_13_14.md section 3 and section 8, test 1)
// ---------------------------------------------------------------------------------------------------------------

mod class_part {
    use super::*;

    /// The class-level fields in write order: (the class field, its member or None, the pawn field).
    fn fields() -> Vec<(String, Option<&'static str>, String)> {
        let mut out = vec![("BaseEncumbranceResistance".to_string(), None, "EncumbranceResistance".to_string())];
        for kind in levelup::DAMAGE_KINDS {
            out.push((format!("Base{kind}DamageModifiers"), Some("ResistanceToImpact"), format!("{kind}ImpactDamageModifier")));
            out.push((
                format!("Base{kind}DamageModifiers"),
                Some("ResistanceToStatusEffect"),
                format!("{kind}StatusEffectDamageModifier"),
            ));
        }
        out
    }

    /// `v` with its init-data fields `set` (by name), at `member` when it is a pair.
    fn with_data(x: &mut Fx, mut v: Value, member: Option<&str>, set: &[(&str, Value)]) -> Value {
        let vm = x.vm();
        let st = v.struct_mut().unwrap();
        let layout = vm.space.classes.struct_layout(st.ty).unwrap().clone();
        let target = match member {
            Some(m) => {
                let (i, _) = layout.field(vm.space.names.find(m).unwrap()).unwrap();
                &mut st.fields[i as usize]
            }
            None => return with_init(vm, v, set),
        };
        let inner = std::mem::replace(target, Value::None);
        *target = with_init(vm, inner, set);
        v
    }

    fn with_init(vm: &Vm, mut v: Value, set: &[(&str, Value)]) -> Value {
        let st = v.struct_mut().unwrap();
        let layout = vm.space.classes.struct_layout(st.ty).unwrap().clone();
        for (f, val) in set {
            let (i, _) = layout.field(vm.space.names.find(f).unwrap()).unwrap();
            st.fields[i as usize] = val.clone();
        }
        v
    }

    /// A controller with a pawn and a class whose thirteen init data are the constants 2 + i (scale 1).
    fn controller(x: &mut Fx) -> (ObjRef, ObjRef, ObjRef, ObjRef) {
        let (controller, m) = x.controller_with_manager("Controller");
        let (_, def) = x.resource();
        let pool = x.create(Some(m), Some(controller), Some(def), false).0.data.unwrap();
        let class = x.new_obj("CharacterClassDefinition");
        let pawn = x.new_obj("Pawn");
        for (i, (field, member, _)) in fields().into_iter().enumerate() {
            let v = x.get(class, &field);
            let v = with_data(x, v, member, &[("BaseValueConstant", Value::Float(2.0 + i as f32)), ("BaseValueScaleConstant", Value::Float(1.0))]);
            x.set(class, &field, v);
        }
        x.set(controller, "Pawn", Value::Object(Some(pawn)));
        x.set(controller, "CharacterClass", Value::Object(Some(class)));
        (controller, pawn, class, pool)
    }

    fn recalc(x: &mut Fx, c: ObjRef) -> Result<Recalculated, VmError> {
        levelup::recalculate_attribute_initialized_state(x.vm(), c)
    }

    /// The thirteen values in order, the controller as the context; the encumbrance value only (its base field is
    /// not touched: the pawn has none), each modifier by its base with the value from its empty stack; the rebase after.
    #[test]
    fn the_thirteen_values_are_written_before_the_rebase() {
        run(|| {
            let mut x = fx();
            let (controller, pawn, _, pool) = controller(&mut x);
            let before = x.vm().space.heap.committed_writes();
            recalc(&mut x, controller).unwrap();
            assert_eq!(x.noted(pool), vec![10, 20, 21], "the rebase ran");
            for (i, (_, member, target)) in fields().into_iter().enumerate() {
                let want = Value::Float(2.0 + i as f32);
                assert_eq!(x.get(pawn, &target), want, "{target}");
                if member.is_some() {
                    assert_eq!(x.get(pawn, &format!("{target}BaseValue")), want, "{target} base");
                }
            }
            assert!(x.vm().space.heap.committed_writes() > before);
        });
    }

    /// A one-entry modifier stack: the value is recomputed from the new base and the stack (ow-attr's fold), so it
    /// differs from the base; the stack is kept.
    #[test]
    fn a_modifier_stack_is_folded_into_the_value() {
        run(|| {
            let mut x = fx();
            let (controller, pawn, _, _) = controller(&mut x);
            let modifier = x.new_obj("AttributeModifier");
            x.set(modifier, "Type", Value::Byte(1));
            x.set(modifier, "Value", Value::Float(3.0));
            let stack = Value::array(vec![Value::Object(Some(modifier))]);
            x.set(pawn, "NormalImpactDamageModifierModifierStack", stack.clone());
            recalc(&mut x, controller).unwrap();
            assert_eq!(x.get(pawn, "NormalImpactDamageModifierBaseValue"), Value::Float(3.0));
            assert_ne!(x.get(pawn, "NormalImpactDamageModifier"), Value::Float(3.0), "the stack applies");
            assert_eq!(x.get(pawn, "NormalImpactDamageModifierModifierStack"), stack, "the stack is kept");
        });
    }

    /// The gates: no pawn, a `Vehicle` pawn, or no class: only the rebase.
    #[test]
    fn the_gates_leave_only_the_rebase() {
        run(|| {
            let mut x = fx();
            for gate in 0..3 {
                let (controller, pawn, _, pool) = controller(&mut x);
                match gate {
                    0 => x.set(controller, "Pawn", Value::Object(None)),
                    1 => {
                        let car = x.new_obj("Vehicle");
                        x.set(controller, "Pawn", Value::Object(Some(car)));
                    }
                    _ => x.set(controller, "CharacterClass", Value::Object(None)),
                }
                recalc(&mut x, controller).unwrap();
                assert_eq!(x.noted(pool), vec![10, 20, 21], "gate {gate}: the rebase");
                assert_eq!(x.get(pawn, "NormalImpactDamageModifier"), Value::Float(0.0), "gate {gate}: not written");
            }
        });
    }

    /// An init-data definition the store has not loaded: `NotRead` naming the class-level part, before any write.
    /// (A mistyped field is covered in `levelup`'s own unit tests: this fixture types `Pawn` and `CharacterClass`.)
    #[test]
    fn an_unloaded_definition_or_a_mistyped_field_refuses_before_any_write() {
        run(|| {
            let mut x = fx();
            let (controller, pawn, class, pool) = controller(&mut x);
            let with_fields = x.vm().find_class("Engine.CharacterClassDefinition").unwrap();
            let lazy = x
                .vm()
                .space
                .alloc_stand_in(with_fields, "Lazy", ow_object::heap::Origin::Default { class: with_fields })
                .unwrap();
            let v = x.get(class, "BaseShockDamageModifiers");
            let v = with_data(&mut x, v, Some("ResistanceToStatusEffect"), &[("InitializationDefinition", Value::Object(Some(lazy)))]);
            x.set(class, "BaseShockDamageModifiers", v);
            let before = x.vm().space.heap.committed_writes();
            let e = recalc(&mut x, controller).unwrap_err();
            match &e {
                VmError::NotYet(n) => {
                    assert_eq!(n.missing, Missing::NotPorted);
                    assert!(n.what.starts_with(levelup::CLASS_NOT_LOADED), "{}", n.what);
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(x.vm().space.heap.committed_writes(), before, "nothing written");
            assert_eq!(x.noted(pool), vec![10], "refused before the rebase");
            assert_eq!(x.get(pawn, "EncumbranceResistance"), Value::Float(0.0));
        });
    }

    /// Reference: unchanged, the class-level part skipped and its fields not read.
    #[test]
    fn reference_skips_the_class_level_part() {
        run(|| {
            let mut x = fx_mode(ParityMode::Reference);
            let (controller, pawn, _, pool) = controller(&mut x);
            let done = recalc(&mut x, controller).unwrap();
            assert!(done.class_parts_skipped);
            assert_eq!(x.noted(pool), vec![10, 20, 21]);
            assert_eq!(x.get(pawn, "NormalImpactDamageModifier"), Value::Float(0.0));
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Resource pool gaps (lane IMPL-RESOURCE-POOL-GAPS; NATIVE_RESOURCE_POOL_GAPS.md sections 1-3, 5)
// ---------------------------------------------------------------------------------------------------------------

mod resource_pool_gaps {
    use super::*;

    #[test]
    fn shield_set_current_value_invokes_reset_idle_hook_after_writing_current_value() {
        run(|| {
            let mut x = fx();
            x.vm().add_service(Vec::<(ObjRef, f32)>::new()).unwrap();
            fn hook(vm: &mut Vm, pool: ObjRef) -> Result<(), VmError> {
                let cur = float(&vm.space, pool, "CurrentValue")?;
                let log = vm.service::<Vec<(ObjRef, f32)>>().unwrap();
                log.borrow_mut().push((pool, cur));
                Ok(())
            }
            x.vm().add_service(ShieldPostStampHookOff(hook)).unwrap();

            let shield = x.pool("ShieldResourcePool");
            x.setf(shield, "MaxValue", 100.0);
            x.ret("ResourcePool.SetCurrentValue", Some(shield), vec![Value::Float(42.0)]);
            assert_eq!(x.f(shield, "CurrentValue"), 42.0);
            assert_eq!(x.f(shield, "PoolIdleDelayStartTime"), 12.5);
            let seen = x.vm().service::<Vec<(ObjRef, f32)>>().unwrap().borrow().clone();
            assert_eq!(seen, vec![(shield, 42.0)], "hook ran after writing CurrentValue");

            // Non-shield pools do not invoke ResetIdleTimerOff during SetCurrentValue.
            for cls in ["ResourcePool", "HealthResourcePool", "AmmoResourcePool", "ExperienceResourcePool"] {
                let p = x.pool(cls);
                x.setf(p, "MaxValue", 100.0);
                x.ret("ResourcePool.SetCurrentValue", Some(p), vec![Value::Float(17.0)]);
                assert_eq!(x.f(p, "CurrentValue"), 17.0);
            }
            let seen = x.vm().service::<Vec<(ObjRef, f32)>>().unwrap().borrow().clone();
            assert_eq!(seen.len(), 1, "only ShieldResourcePool triggers the hook");
        });
    }

    #[test]
    fn create_pool_at_index_spawns_manager_and_returns_none_without_spawning_on_none_def() {
        run(|| {
            let mut x = fx();
            let owner = x.new_obj("Controller");
            x.set(owner, "Role", Value::Byte(3));
            let (_, def) = x.resource();
            // PoolDef == None: returns None without spawning or writing back out Mgr.
            let before = x.w.actors().borrow().list().len();
            let call = x
                .call(
                    "ResourcePoolManager.CreatePoolAtIndex",
                    None,
                    vec![
                        Value::Object(None),
                        Value::Object(Some(owner)),
                        Value::Object(None),
                        Value::Int(0),
                        Value::Byte(1),
                    ],
                )
                .unwrap();
            assert_eq!(call.ret, Value::Object(None));
            assert_eq!(call.outs[0], Value::Object(None));
            assert_eq!(x.w.actors().borrow().list().len(), before, "no manager spawned on None PoolDef");

            // Valid PoolDef with Mgr == None and authoritative Owner: spawns manager, writes back out Mgr, creates slot 0.
            let call = x
                .call(
                    "ResourcePoolManager.CreatePoolAtIndex",
                    None,
                    vec![
                        Value::Object(None),
                        Value::Object(Some(owner)),
                        Value::Object(Some(def)),
                        Value::Int(0),
                        Value::Byte(1),
                    ],
                )
                .unwrap();
            let Value::Object(Some(pool)) = call.ret else {
                panic!("expected created pool, got {:?}", call.ret);
            };
            let Value::Object(Some(mgr)) = call.outs[0] else {
                panic!("expected out Mgr written back, got {:?}", call.outs[0]);
            };
            assert_eq!(slot(&x.w.vm.space, mgr, 0).unwrap(), Some(pool));
            assert_eq!(x.get(pool, "PoolGUID"), Value::Byte(1));
        });
    }

    #[test]
    fn controller_lookup_falls_back_to_willow_vehicle_only() {
        run(|| {
            let mut x = fx();
            let (controller, m) = x.controller_with_manager("Controller");
            let veh = x.new_obj("WillowVehicle");
            let vmgr = x.new_obj("ResourcePoolManager");
            x.set(vmgr, "Role", Value::Byte(3));
            x.set(vmgr, "Owner", Value::Object(Some(veh)));
            x.set(veh, "ResourcePoolManager", Value::Object(Some(vmgr)));
            x.set(controller, "Pawn", Value::Object(Some(veh)));
            let (res_veh, def_veh) = x.resource();
            let (r_veh, _) = x.create(Some(vmgr), Some(veh), Some(def_veh), false);

            // Controller misses -> falls back to driven WillowVehicle's ResourcePoolManager (bCreate = false).
            let call = x
                .call(
                    "Controller.GetResourcePoolForResourceDefinition",
                    Some(controller),
                    vec![Value::Object(Some(res_veh)), Value::Bool(true)],
                )
                .unwrap();
            assert_eq!(x.read(&call.ret), r_veh);
            assert_eq!(pools_of(&x.w.vm.space, m).unwrap().len(), 0, "did not create on controller");

            // Missing on both controller and WillowVehicle -> creates on controller when bCreate = true.
            let (res_new, _) = x.resource();
            let call = x
                .call(
                    "Controller.GetResourcePoolForResourceDefinition",
                    Some(controller),
                    vec![Value::Object(Some(res_new)), Value::Bool(true)],
                )
                .unwrap();
            let made = x.read(&call.ret);
            assert_eq!(made.manager, Some(m));

            // WillowWeaponPawn is NOT a WillowVehicle -> fallback skipped, creates on controller.
            let turret = x.new_obj("WillowWeaponPawn");
            x.set(controller, "Pawn", Value::Object(Some(turret)));
            let (res_turret, _) = x.resource();
            let call = x
                .call(
                    "Controller.GetResourcePoolForResourceDefinition",
                    Some(controller),
                    vec![Value::Object(Some(res_turret)), Value::Bool(true)],
                )
                .unwrap();
            assert_eq!(x.read(&call.ret).manager, Some(m));
        });
    }

    #[test]
    fn query_pool_resolves_gri_vehicle_owner_and_non_provider_returns_none() {
        run(|| {
            let mut x = fx();
            // 1. GameReplicationInfo via GameReplicationInfoAttributeContextResolver.
            let gri = x.new_obj("GameReplicationInfo");
            let gri_mgr = x.new_obj("ResourcePoolManager");
            x.set(gri_mgr, "Role", Value::Byte(3));
            x.set(gri_mgr, "Owner", Value::Object(Some(gri)));
            x.set(gri, "ResourcePoolManager", Value::Object(Some(gri_mgr)));
            let wi = x.wi;
            x.set(wi, "GRI", Value::Object(Some(gri)));
            let (res_gri, def_gri) = x.resource();
            let gri_resolver = x.new_obj("GameReplicationInfoAttributeContextResolver");
            x.set(res_gri, "ResourceContextResolver", Value::Object(Some(gri_resolver)));
            let (r_gri, _) = x.create(Some(gri_mgr), Some(gri), Some(def_gri), false);
            let dummy = x.new_obj("Actor");
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_gri }, dummy).unwrap(),
                r_gri.data
            );

            // 2. WillowVehicle via VehicleAttributeContextResolver (direct Vehicle or Controller whose Pawn is Vehicle;
            // Pawn and WillowWeaponPawn -> None, matching Engine.upk VehicleAttributeContextResolver.GetAttributeContext).
            let veh = x.new_obj("WillowVehicle");
            let veh_mgr = x.new_obj("ResourcePoolManager");
            x.set(veh_mgr, "Role", Value::Byte(3));
            x.set(veh_mgr, "Owner", Value::Object(Some(veh)));
            x.set(veh, "ResourcePoolManager", Value::Object(Some(veh_mgr)));
            let (res_veh, def_veh) = x.resource();
            let veh_resolver = x.new_obj("VehicleAttributeContextResolver");
            x.set(res_veh, "ResourceContextResolver", Value::Object(Some(veh_resolver)));
            let (r_veh, _) = x.create(Some(veh_mgr), Some(veh), Some(def_veh), false);
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_veh }, veh).unwrap(),
                r_veh.data
            );
            let (veh_ctrl, _) = x.controller_with_manager("Controller");
            x.set(veh_ctrl, "Pawn", Value::Object(Some(veh)));
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_veh }, veh_ctrl).unwrap(),
                r_veh.data
            );
            let driver = x.new_obj("Pawn");
            x.set(driver, "DrivenVehicle", Value::Object(Some(veh)));
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_veh }, driver).unwrap(),
                None,
                "Engine.VehicleAttributeContextResolver checks Vehicle(src) and Controller(src).Pawn, not Pawn.DrivenVehicle"
            );
            let weapon_pawn = x.new_obj("WillowWeaponPawn");
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_veh }, weapon_pawn).unwrap(),
                None,
                "WillowWeaponPawn is not an IResourcePoolProvider"
            );

            // 3. Non-provider owner (Pawn) via OwnerAttributeContextResolver -> Ok(None); non-Actor -> Ok(None).
            let (res_own, _) = x.resource();
            let own_resolver = x.new_obj("OwnerAttributeContextResolver");
            x.set(res_own, "ResourceContextResolver", Value::Object(Some(own_resolver)));
            let child = x.new_obj("Actor");
            x.set(child, "Owner", Value::Object(Some(driver)));
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_own }, child).unwrap(),
                None
            );
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_gri }, res_own).unwrap(),
                None,
                "Engine.GameReplicationInfoAttributeContextResolver returns None for non-Actor sources"
            );

            // 4. Controller resolver falls back to driven WillowVehicle when controller has no pool.
            let (controller, _) = x.controller_with_manager("Controller");
            x.set(controller, "Pawn", Value::Object(Some(veh)));
            let ctrl_resolver = x.new_obj("ControllerAttributeContextResolver");
            x.set(res_veh, "ResourceContextResolver", Value::Object(Some(ctrl_resolver)));
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_veh }, controller).unwrap(),
                r_veh.data
            );
        });
    }

    #[test]
    fn reference_mode_keeps_pre_gaps_not_read_refusals() {
        run(|| {
            let mut r = fx_mode(ParityMode::Reference);
            let owner = r.new_obj("Controller");
            r.set(owner, "Role", Value::Byte(3));
            let (res, def) = r.resource();

            // 1. CreatePoolAtIndex with Mgr == None stays NotRead in Reference.
            let err = r
                .call(
                    "ResourcePoolManager.CreatePoolAtIndex",
                    None,
                    vec![
                        Value::Object(None),
                        Value::Object(Some(owner)),
                        Value::Object(Some(def)),
                        Value::Int(0),
                        Value::Byte(1),
                    ],
                )
                .unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead), "{err:?}");

            // 2. DeletePool with Mgr != PoolRef.PoolManager stays NotRead in Reference.
            let m_a = r.new_obj("ResourcePoolManager");
            let m_b = r.new_obj("ResourcePoolManager");
            let (pool_ref, _) = r.create(Some(m_b), Some(owner), Some(def), false);
            let ref_val = r.ref_value(pool_ref);
            let err = r
                .call(
                    "ResourcePoolManager.DeletePool",
                    None,
                    vec![Value::Object(Some(m_a)), ref_val],
                )
                .unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead), "{err:?}");

            // 3. Controller lookup + preflight with Vehicle pawn stay NotRead in Reference.
            let (ctrl, _) = r.controller_with_manager("Controller");
            let veh = r.new_obj("WillowVehicle");
            r.set(ctrl, "Pawn", Value::Object(Some(veh)));
            let err = controller_pool_preflight(r.vm(), ctrl, Some(res)).unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead), "{err:?}");
            let err = r
                .call(
                    "Controller.GetResourcePoolForResourceDefinition",
                    Some(ctrl),
                    vec![Value::Object(Some(res)), Value::Bool(false)],
                )
                .unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead), "{err:?}");

            // 4. query_pool with non-ControllerAttributeContextResolver stays NotRead in Reference.
            let gri_resolver = r.new_obj("GameReplicationInfoAttributeContextResolver");
            r.set(res, "ResourceContextResolver", Value::Object(Some(gri_resolver)));
            let dummy = r.new_obj("Actor");
            let err = r.vm().engine_query(EngineQuery::ResourcePool { resource: res }, dummy).unwrap_err();
            assert!(
                matches!(err, ow_attr::api::AttrError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead),
                "{err:?}"
            );
        });
    }

    #[test]
    fn post_write_refusals_in_set_current_and_create_pool_at_index_mark_after_partial_writes() {
        run(|| {
            // 1. SetCurrentValue hook failure after writing CurrentValue marks after_partial_writes.
            let mut x = fx();
            fn failing_hook(_vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
                Err(NotYet::not_ported("synthetic post-stamp hook stop", GAPS_RECORD).into())
            }
            x.vm().add_service(ShieldPostStampHookOff(failing_hook)).unwrap();
            let shield = x.pool("ShieldResourcePool");
            x.setf(shield, "MaxValue", 100.0);
            let err = x
                .call("ResourcePool.SetCurrentValue", Some(shield), vec![Value::Float(25.0)])
                .unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if n.what.starts_with("stopped after partial writes:")),
                "SetCurrentValue post-write failure must carry after_partial_writes: {err:?}"
            );
            assert_eq!(x.f(shield, "CurrentValue"), 25.0);

            // 2. DeletePool on an unloaded/slotless manager refuses write-free with NotRead.
            let mgr_cls = x.vm().find_class("Engine.ResourcePoolManager").unwrap();
            let stand_in = x
                .vm()
                .space
                .alloc_stand_in(mgr_cls, "LazyMgr", ow_object::heap::Origin::Default { class: mgr_cls })
                .unwrap();
            let invalid = x.ref_value(PoolRef::INVALID);
            let writes_before = x.vm().space.heap.committed_writes();
            let err = x
                .call(
                    "ResourcePoolManager.DeletePool",
                    None,
                    vec![Value::Object(Some(stand_in)), invalid],
                )
                .unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead), "{err:?}");
            assert_eq!(x.vm().space.heap.committed_writes(), writes_before);
        });
    }

    #[test]
    fn delete_pool_shutdown_refusal_before_heap_write_marks_after_partial_writes() {
        run(|| {
            let mut x = fx();
            let owner = x.new_obj("Controller");
            x.set(owner, "Role", Value::Byte(3));
            let m_a = x.new_obj("ResourcePoolManager");
            x.set(m_a, "Role", Value::Byte(3));
            x.set(m_a, "Owner", Value::Object(Some(owner)));
            let m_b = x.new_obj("ResourcePoolManager");
            x.set(m_b, "Role", Value::Byte(3));
            x.set(m_b, "Owner", Value::Object(Some(owner)));
            let (res, def) = x.resource();
            // Create a RefusingShutDownPool in MgrA (its ShutDown calls ResetIdleTimer, refusing with NotYet before
            // performing any heap write) and a normal ResourcePool in MgrB for the same Resource.
            let ref_cls = x.vm().find_class("Engine.RefusingShutDownPool").unwrap();
            x.set(res, "DefaultResourcePoolClass", Value::Class(Some(ref_cls)));
            let (ref_a, _) = x.create(Some(m_a), Some(owner), Some(def), false);
            let dest_fail = ref_a.data.unwrap();
            let base_pool_cls = x.vm().find_class("Engine.ResourcePool").unwrap();
            x.set(res, "DefaultResourcePoolClass", Value::Class(Some(base_pool_cls)));
            let (ref_b, _) = x.create(Some(m_b), Some(owner), Some(def), false);
            // Preload RefusingShutDownPool class code so DeletePool's load-free ShutDown check passes and enters ShutDown.
            let _ = x.vm().find_method(ref_cls, "ShutDown", None).unwrap();

            let ref_val = x.ref_value(ref_b);
            let writes_before = x.vm().space.heap.committed_writes();
            let err = x
                .call("ResourcePoolManager.DeletePool", None, vec![Value::Object(Some(m_a)), ref_val])
                .unwrap_err();
            assert_eq!(
                x.vm().space.heap.committed_writes(),
                writes_before,
                "ShutDown refused before performing any heap write"
            );
            assert!(
                matches!(err, VmError::NotYet(ref n) if n.what.starts_with("stopped after partial writes:")),
                "PoolMaps removal before ShutDown refusal must carry after_partial_writes: {err:?}"
            );
            // (a) PoolMaps entry for Resource is already removed from MgrA.
            assert_eq!(map_slot(x.vm(), m_a, res).unwrap(), None);
            // (b) MgrA's slot still holds dest_fail.
            assert_eq!(slot(&x.vm().space, m_a, ref_a.index).unwrap(), Some(dest_fail));
            // (c) MgrB is untouched.
            assert_eq!(map_slot(x.vm(), m_b, res).unwrap(), Some(ref_b.index));
            assert_eq!(slot(&x.vm().space, m_b, ref_b.index).unwrap(), ref_b.data);
        });
    }

    #[test]
    fn query_pool_creation_boundary_and_outer_resolvers_are_load_free() {
        run(|| {
            const CREATION_LAYER: &str = "mutable world/pool creation inside EngineQuery::ResourcePool";
            let mut x = fx();
            // Install standard ow-attr resolvers so we exercise the full outer resolver entry points.
            x.vm().attrs = Rc::new(ow_attr::registry::AttributeSystem::standard().unwrap());
            let (ctrl, m) = x.controller_with_manager("Controller");
            let ctrl_res = x.new_obj("ControllerAttributeContextResolver");

            // 1. Authoritative manager with free slot + DefaultResourcePoolDefinition == None -> Ok(None) (0 writes).
            let (res_no_def, _) = x.resource();
            x.set(res_no_def, "ResourceContextResolver", Value::Object(Some(ctrl_res)));
            x.set(res_no_def, "DefaultResourcePoolDefinition", Value::Object(None));
            let before = Counters::read(x.vm());
            assert_eq!(
                x.vm()
                    .engine_query(EngineQuery::ResourcePool { resource: res_no_def }, ctrl)
                    .unwrap(),
                None
            );
            assert_eq!(Counters::read(x.vm()), before);

            // 2. Non-authoritative manager -> Ok(None) (0 writes).
            let (res_miss, _) = x.resource();
            x.set(res_miss, "ResourceContextResolver", Value::Object(Some(ctrl_res)));
            x.set(m, "Role", Value::Byte(1));
            let before = Counters::read(x.vm());
            assert_eq!(
                x.vm()
                    .engine_query(EngineQuery::ResourcePool { resource: res_miss }, ctrl)
                    .unwrap(),
                None
            );
            assert_eq!(Counters::read(x.vm()), before);
            x.set(m, "Role", Value::Byte(3));

            // 3. Unloaded/slotless DefaultResourcePoolDefinition -> write-free NotRead.
            let def_cls = x.vm().find_class("Engine.ResourcePoolDefinition").unwrap();
            let lazy_def = x
                .vm()
                .space
                .alloc_stand_in(def_cls, "LazyPoolDef", ow_object::heap::Origin::Resource { package: 0, index: 99 })
                .unwrap();
            let (res_lazy_def, _) = x.resource();
            x.set(res_lazy_def, "ResourceContextResolver", Value::Object(Some(ctrl_res)));
            x.set(res_lazy_def, "DefaultResourcePoolDefinition", Value::Object(Some(lazy_def)));
            let before = Counters::read(x.vm());
            let err = x
                .vm()
                .engine_query(EngineQuery::ResourcePool { resource: res_lazy_def }, ctrl)
                .unwrap_err();
            assert!(
                matches!(err, ow_attr::api::AttrError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead),
                "{err:?}"
            );
            assert_eq!(Counters::read(x.vm()), before);

            // 4. Authoritative provider with ResourcePoolManager == None in a live world -> LayerAbsent (0 writes);
            //    non-authoritative provider with ResourcePoolManager == None -> Ok(None) (0 writes).
            let ctrl_no_mgr = x.new_obj("Controller");
            x.set(ctrl_no_mgr, "Role", Value::Byte(3));
            let before = Counters::read(x.vm());
            let err = x
                .vm()
                .engine_query(EngineQuery::ResourcePool { resource: res_miss }, ctrl_no_mgr)
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    ow_attr::api::AttrError::NotYet(ref n) if n.missing == ow_core::Missing::LayerAbsent(CREATION_LAYER)
                ),
                "{err:?}"
            );
            assert_eq!(Counters::read(x.vm()), before);
            x.set(ctrl_no_mgr, "Role", Value::Byte(1));
            assert_eq!(
                x.vm()
                    .engine_query(EngineQuery::ResourcePool { resource: res_miss }, ctrl_no_mgr)
                    .unwrap(),
                None
            );

            // 5. Full 16-slot authoritative manager -> Ok(None) (0 writes, no LayerAbsent).
            let (full_ctrl, full_m) = x.controller_with_manager("Controller");
            for _ in 0..POOL_SLOTS {
                let (_, d) = x.resource();
                let (made, _) = x.create(Some(full_m), Some(full_ctrl), Some(d), false);
                assert!(made.data.is_some());
            }
            let before = Counters::read(x.vm());
            assert_eq!(
                x.vm()
                    .engine_query(EngineQuery::ResourcePool { resource: res_miss }, full_ctrl)
                    .unwrap(),
                None,
                "full 16-slot authoritative manager cannot create and must return None"
            );
            assert_eq!(Counters::read(x.vm()), before);

            // 6. Full outer ow-attr resolver entry points (ResourcePoolAttributeContextResolver and
            //    WeaponResourcePoolAttributeContextResolver): off-hand selection + load-free checks.
            let obj_c = x.vm().find_class("Engine.Object").unwrap();
            let actor_c = x.vm().find_class("Engine.Actor").unwrap();
            let res_def_c = x.vm().find_class("Engine.ResourceDefinition").unwrap();
            let n_resource = x.vm().space.names.intern("Resource");
            let n_primary = x.vm().space.names.intern("PrimaryHandResource");
            let n_offhand = x.vm().space.names.intern("OffHandResource");
            let n_boffhand = x.vm().space.names.intern("bOffHand");
            let n_instigator = x.vm().space.names.intern("Instigator");
            let n_chain = x.vm().space.names.intern("ContextResolverChain");
            let rp_cls = x
                .vm()
                .space
                .classes
                .define(
                    "Engine.ResourcePoolAttributeContextResolver",
                    Some(obj_c),
                    vec![ow_object::layout::PropertyDecl::new(
                        n_resource,
                        PropKind::Object { class: res_def_c },
                    )],
                )
                .unwrap();
            let wrp_cls = x
                .vm()
                .space
                .classes
                .define(
                    "Engine.WeaponResourcePoolAttributeContextResolver",
                    Some(obj_c),
                    vec![
                        ow_object::layout::PropertyDecl::new(
                            n_primary,
                            PropKind::Object { class: res_def_c },
                        ),
                        ow_object::layout::PropertyDecl::new(
                            n_offhand,
                            PropKind::Object { class: res_def_c },
                        ),
                    ],
                )
                .unwrap();
            let weapon_c = x
                .vm()
                .space
                .classes
                .define(
                    "Engine.Weapon",
                    Some(actor_c),
                    vec![
                        ow_object::layout::PropertyDecl::new(
                            n_boffhand,
                            PropKind::Byte { enum_: None },
                        ),
                        ow_object::layout::PropertyDecl::new(
                            n_instigator,
                            PropKind::Object { class: actor_c },
                        ),
                    ],
                )
                .unwrap();
            let willow_weapon_c = x
                .vm()
                .space
                .classes
                .define("WillowGame.WillowWeapon", Some(weapon_c), vec![])
                .unwrap();

            let (res_primary, def_primary) = x.resource();
            let (res_offhand, def_offhand) = x.resource();
            x.set(res_primary, "ResourceContextResolver", Value::Object(Some(ctrl_res)));
            x.set(res_offhand, "ResourceContextResolver", Value::Object(Some(ctrl_res)));
            let (pool_primary, _) = x.create(Some(m), Some(ctrl), Some(def_primary), false);
            let (pool_offhand, _) = x.create(Some(m), Some(ctrl), Some(def_offhand), false);
            let pawn = x.new_obj("Pawn");
            x.set(pawn, "Controller", Value::Object(Some(ctrl)));
            let off_gun = x
                .vm()
                .space
                .alloc(willow_weapon_c, "OffGun", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            x.set(off_gun, "Instigator", Value::Object(Some(pawn)));
            x.set(off_gun, "bOffHand", Value::Byte(1));
            let wrp = x
                .vm()
                .space
                .alloc(wrp_cls, "WeaponPoolResolver", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            x.set(wrp, "PrimaryHandResource", Value::Object(Some(res_primary)));
            x.set(wrp, "OffHandResource", Value::Object(Some(res_offhand)));

            let attr_c = x
                .vm()
                .space
                .classes
                .define(
                    "Engine.AttributeDefinition",
                    Some(obj_c),
                    vec![ow_object::layout::PropertyDecl::new(
                        n_chain,
                        PropKind::Array(Box::new(PropKind::Object { class: obj_c })),
                    )],
                )
                .unwrap();
            let attr_wrp = x
                .vm()
                .space
                .alloc(attr_c, "AttrWRP", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            x.set(attr_wrp, "ContextResolverChain", Value::array(vec![Value::Object(Some(wrp))]));

            let sys = Rc::clone(&x.vm().attrs);
            // Off-hand WillowWeapon selects OffHandResource -> resolves to pool_offhand (not pool_primary).
            assert_eq!(
                sys.resolve_context(attr_wrp, Some(off_gun), &mut EvalCx::new(x.vm()))
                    .unwrap(),
                pool_offhand.data
            );
            assert_ne!(pool_offhand.data, pool_primary.data);

            // Outer ResourcePoolAttributeContextResolver with resident resolver + resource and missing pool on
            // authoritative manager -> LayerAbsent with zero heap writes, zero DefStore loads, and NO partial-writes
            // prefix.
            let rp_miss = x
                .vm()
                .space
                .alloc(rp_cls, "RPMiss", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            x.set(rp_miss, "Resource", Value::Object(Some(res_miss)));
            let attr_rp = x
                .vm()
                .space
                .alloc(attr_c, "AttrRP", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            x.set(attr_rp, "ContextResolverChain", Value::array(vec![Value::Object(Some(rp_miss))]));
            let before = Counters::read(x.vm());
            let err = sys
                .resolve_context(attr_rp, Some(ctrl), &mut EvalCx::new(x.vm()))
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    ow_attr::api::AttrError::NotYet(ref n)
                        if n.missing == ow_core::Missing::LayerAbsent(CREATION_LAYER)
                            && !ow_core::notyet::is_partial_writes(&n.what)
                ),
                "{err:?}"
            );
            assert_eq!(Counters::read(x.vm()), before);

            // Inside an `ow_attr::eval::load_free` scope, an unloaded resolver handle refuses write-free with NotPorted
            // and 0 loads.
            let lazy_rp = x
                .vm()
                .space
                .alloc_stand_in(rp_cls, "LazyRP", ow_object::heap::Origin::Resource { package: 0, index: 123 })
                .unwrap();
            x.set(attr_rp, "ContextResolverChain", Value::array(vec![Value::Object(Some(lazy_rp))]));
            let before = Counters::read(x.vm());
            let err = ow_attr::eval::load_free("pools::tests", || {
                sys.resolve_context(attr_rp, Some(ctrl), &mut EvalCx::new(x.vm()))
            })
            .unwrap_err();
            assert!(
                matches!(
                    err,
                    ow_attr::api::AttrError::NotYet(ref n)
                        if n.missing == ow_core::Missing::NotPorted && !ow_core::notyet::is_partial_writes(&n.what)
                ),
                "{err:?}"
            );
            assert_eq!(Counters::read(x.vm()), before);
        });
    }

    #[test]
    fn outer_pool_resolvers_load_cooked_assets_outside_load_free_and_mark_partial_writes() {
        run(|| {
            use ow_defs::DefStore;
            use ow_defs::identity::IdentityPolicy;
            use ow_object::heap::{ObjectSpace, Origin};
            use std::sync::atomic::{AtomicU32, Ordering};

            static NEXT: AtomicU32 = AtomicU32::new(0);
            const CREATION_LAYER: &str = "mutable world/pool creation inside EngineQuery::ResourcePool";

            // Build a synthetic Engine.upk with an unloaded WeaponResourcePoolAttributeContextResolver and
            // ResourcePoolAttributeContextResolver holding cooked ResourceDefinition exports, so we exercise real
            // DefStore lazy loading outside `load_free` (L8 equip_gun path) vs refusal inside `load_free`.
            let mut t = ScriptToy::with_imports(&[
                "Class",
                "Function",
                "State",
                "ObjectProperty",
                "ByteProperty",
                "IntProperty",
                "FloatProperty",
                "BoolProperty",
                "StructProperty",
                "ArrayProperty",
            ]);
            let obj = t.class("Object", 0);
            let actor = t.class("Actor", obj);
            t.prop("Byte", actor, "Role", 0, 0);
            let wi = t.class("WorldInfo", actor);
            t.prop("Float", wi, "TimeSeconds", 0, 0);
            let ctrl_cls = t.class("Controller", actor);
            t.prop("Object", ctrl_cls, "ResourcePoolManager", 0, obj);
            let pawn_cls = t.class("Pawn", actor);
            t.prop("Object", pawn_cls, "Controller", 0, ctrl_cls);
            let weap_cls = t.class("Weapon", actor);
            t.prop("Object", weap_cls, "Instigator", 0, pawn_cls);
            t.prop("Byte", weap_cls, "bOffHand", 0, 0);
            let pool_def_cls = t.class("ResourcePoolDefinition", obj);
            t.prop("Object", pool_def_cls, "Resource", 0, obj);
            let res_def_cls = t.class("ResourceDefinition", obj);
            t.prop("Object", res_def_cls, "DefaultResourcePoolDefinition", 0, pool_def_cls);
            t.prop("Object", res_def_cls, "ResourceContextResolver", 0, obj);
            let pool_cls = t.class("ResourcePool", obj);
            t.prop("Object", pool_cls, "Definition", 0, pool_def_cls);
            let pool_mgr_cls = t.class("ResourcePoolManager", actor);
            prop_dim(&mut t, "Object", pool_mgr_cls, "ResourcePools", 16, pool_cls);
            let ctrl_res_cls = t.class("ControllerAttributeContextResolver", obj);
            let wrp_cls = t.class("WeaponResourcePoolAttributeContextResolver", obj);
            t.prop("Object", wrp_cls, "PrimaryHandResource", 0, res_def_cls);
            t.prop("Object", wrp_cls, "OffHandResource", 0, res_def_cls);
            let rp_cls = t.class("ResourcePoolAttributeContextResolver", obj);
            t.prop("Object", rp_cls, "Resource", 0, res_def_cls);
            let attr_holder_cls = t.class("ToyAttrHolder", obj);
            t.prop("Object", attr_holder_cls, "WeaponResolver", 0, wrp_cls);
            t.prop("Object", attr_holder_cls, "MissResolver", 0, rp_cls);

            let none = t.none;
            let mut empty = ints(&[0]);
            empty.extend_from_slice(&none);
            let ctrl_res_exp = t.p.add_export(ctrl_res_cls, "CtrlRes_Cooked", empty.clone());
            let pool_def_exp = t.p.add_export(pool_def_cls, "PoolDef_Cooked", empty.clone());
            let mut res_ok_bytes = ints(&[0]);
            res_ok_bytes.extend(t.p.object_tag("DefaultResourcePoolDefinition", pool_def_exp));
            res_ok_bytes.extend(t.p.object_tag("ResourceContextResolver", ctrl_res_exp));
            res_ok_bytes.extend_from_slice(&none);
            let res_ok_exp = t.p.add_export(res_def_cls, "Res_Primary_Cooked", res_ok_bytes);
            let mut res_miss_bytes = ints(&[0]);
            res_miss_bytes.extend(t.p.object_tag("DefaultResourcePoolDefinition", pool_def_exp));
            res_miss_bytes.extend(t.p.object_tag("ResourceContextResolver", ctrl_res_exp));
            res_miss_bytes.extend_from_slice(&none);
            let res_miss_exp = t.p.add_export(res_def_cls, "Res_Miss_Cooked", res_miss_bytes);

            let mut wrp_bytes = ints(&[0]);
            wrp_bytes.extend(t.p.object_tag("PrimaryHandResource", res_ok_exp));
            wrp_bytes.extend_from_slice(&none);
            let wrp_exp = t.p.add_export(wrp_cls, "WRP_Cooked", wrp_bytes);

            let mut rp_miss_bytes = ints(&[0]);
            rp_miss_bytes.extend(t.p.object_tag("Resource", res_miss_exp));
            rp_miss_bytes.extend_from_slice(&none);
            let rp_miss_exp = t.p.add_export(rp_cls, "RP_Miss_Cooked", rp_miss_bytes);

            let mut holder_bytes = ints(&[0]);
            holder_bytes.extend(t.p.object_tag("WeaponResolver", wrp_exp));
            holder_bytes.extend(t.p.object_tag("MissResolver", rp_miss_exp));
            holder_bytes.extend_from_slice(&none);
            t.p.add_export(attr_holder_cls, "Holder", holder_bytes);
            let bytes = t.p.build();

            let dir = std::env::temp_dir().join(format!(
                "ow-world-pools-outer-load-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let defs = DefStore::from_synthetic(
                &dir,
                &[("Engine.upk", &bytes)],
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .unwrap();
            let attrs = Rc::new(ow_attr::registry::AttributeSystem::standard().unwrap());
            let mut vm = Vm::new(ObjectSpace::new(), defs, attrs.clone(), ParityMode::Off);
            let actor_id = vm.find_class("Engine.Actor").unwrap();
            let wi_id = vm.find_class("Engine.WorldInfo").unwrap();
            let world_info = vm.space.alloc(wi_id, "WorldInfo_0", None, Origin::Runtime).unwrap();
            let actors = vm.add_service(crate::actors::Actors::new(actor_id)).unwrap();
            actors.borrow_mut().place_world_info(world_info).unwrap();
            crate::query::install(&mut vm).unwrap();
            Pack.register(&mut vm).unwrap();

            // Load Holder so its two resolver fields are unloaded Origin::Resource stand-in handles.
            let holder = vm
                .defs
                .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.Holder").unwrap())
                .unwrap()
                .unwrap();
            let read_ref = |vm: &Vm, o: ObjRef, name: &str| -> ObjRef {
                let c = vm.space.heap.get(o).unwrap().class;
                let p = vm.space.prop(c, name).unwrap();
                match vm.space.read(o, PropAddr::scalar(p)).unwrap() {
                    Value::Object(Some(r)) => *r,
                    other => panic!("{name}: {other:?}"),
                }
            };
            let wrp_handle = read_ref(&vm, holder, "WeaponResolver");
            let rp_miss_handle = read_ref(&vm, holder, "MissResolver");
            assert!(vm.defs.is_unloaded(&vm.space, wrp_handle), "WeaponResolver starts unloaded");
            assert!(vm.defs.is_unloaded(&vm.space, rp_miss_handle), "MissResolver starts unloaded");

            // Create authoritative controller + weapon + pool manager with a pool registered for Res_Primary_Cooked.
            let obj_id = vm.find_class("Engine.Object").unwrap();
            let ctrl_id = vm.find_class("Engine.Controller").unwrap();
            let pawn_id = vm.find_class("Engine.Pawn").unwrap();
            let weap_id = vm.find_class("Engine.Weapon").unwrap();
            let mgr_id = vm.find_class("Engine.ResourcePoolManager").unwrap();
            let pool_id = vm.find_class("Engine.ResourcePool").unwrap();
            let n_chain = vm.space.names.intern("ContextResolverChain");
            let attr_id = vm
                .space
                .classes
                .define(
                    "Engine.AttributeDefinition",
                    Some(obj_id),
                    vec![ow_object::layout::PropertyDecl::new(
                        n_chain,
                        PropKind::Array(Box::new(PropKind::Object { class: obj_id })),
                    )],
                )
                .unwrap();

            let ctrl = vm.space.alloc(ctrl_id, "Ctrl_0", None, Origin::Runtime).unwrap();
            let pawn = vm.space.alloc(pawn_id, "Pawn_0", None, Origin::Runtime).unwrap();
            let weap = vm.space.alloc(weap_id, "Weap_0", None, Origin::Runtime).unwrap();
            let mgr = vm.space.alloc(mgr_id, "Mgr_0", None, Origin::Runtime).unwrap();
            let pool = vm.space.alloc(pool_id, "Pool_0", None, Origin::Runtime).unwrap();
            let attr = vm.space.alloc(attr_id, "Attr_0", None, Origin::Runtime).unwrap();
            let set_f = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
                let c = vm.space.heap.get(o).unwrap().class;
                let p = vm.space.prop(c, name).unwrap();
                vm.space.write(o, PropAddr::scalar(p), v).unwrap();
            };
            let res_ok = vm
                .defs
                .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.Res_Primary_Cooked").unwrap())
                .unwrap()
                .unwrap();
            let pool_def = read_ref(&vm, res_ok, "DefaultResourcePoolDefinition");
            let ctrl_res_obj = read_ref(&vm, res_ok, "ResourceContextResolver");
            vm.defs.ensure_loaded(&mut vm.space, pool_def).unwrap();
            assert!(
                vm.defs.is_unloaded(&vm.space, ctrl_res_obj),
                "Resource.ResourceContextResolver starts unloaded (matching L8 equip_gun)"
            );
            set_f(&mut vm, pool_def, "Resource", Value::Object(Some(res_ok)));
            set_f(&mut vm, pool, "Definition", Value::Object(Some(pool_def)));
            set_f(&mut vm, ctrl, "Role", Value::Byte(3));
            set_f(&mut vm, ctrl, "ResourcePoolManager", Value::Object(Some(mgr)));
            set_f(&mut vm, mgr, "Role", Value::Byte(3));
            set_f(&mut vm, pawn, "Controller", Value::Object(Some(ctrl)));
            set_f(&mut vm, weap, "Instigator", Value::Object(Some(pawn)));
            set_f(&mut vm, weap, "bOffHand", Value::Byte(0));
            let pools_prop = vm.space.prop(mgr_id, "ResourcePools").unwrap();
            vm.space.write(mgr, PropAddr::element(pools_prop, 0), Value::Object(Some(pool))).unwrap();
            vm.service::<PoolMaps>().unwrap().borrow_mut().set(mgr, res_ok, 0);

            // (b1) Inside load_free: unloaded WeaponResourcePoolAttributeContextResolver refuses write-free (0 loads).
            set_f(&mut vm, attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(wrp_handle))]));
            let loads_before = vm.defs.load_transitions();
            let err = ow_attr::eval::load_free("test_scope", || {
                attrs.resolve_context(attr, Some(weap), &mut EvalCx::new(&mut vm))
            })
            .unwrap_err();
            assert!(
                matches!(
                    err,
                    ow_attr::api::AttrError::NotYet(ref n)
                        if n.missing == ow_core::Missing::NotPorted && !ow_core::notyet::is_partial_writes(&n.what)
                ),
                "load_free refuses unloaded resolver write-free: {err:?}"
            );
            assert_eq!(vm.defs.load_transitions(), loads_before, "0 loads inside load_free");
            assert!(vm.defs.is_unloaded(&vm.space, wrp_handle));

            // (b2) Inside load_free: even with a resident outer resolver and resident Resource, an unloaded
            //      Resource.ResourceContextResolver refuses write-free with 0 loads and no after_partial_writes.
            let rp_cls_id = vm.find_class("Engine.ResourcePoolAttributeContextResolver").unwrap();
            let rp_res_only = vm.space.alloc(rp_cls_id, "RP_Resident", None, Origin::Runtime).unwrap();
            set_f(&mut vm, rp_res_only, "Resource", Value::Object(Some(res_ok)));
            set_f(&mut vm, attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(rp_res_only))]));
            let loads_before = vm.defs.load_transitions();
            let err = ow_attr::eval::load_free("test_scope", || {
                attrs.resolve_context(attr, Some(ctrl), &mut EvalCx::new(&mut vm))
            })
            .unwrap_err();
            assert!(
                matches!(
                    err,
                    ow_attr::api::AttrError::NotYet(ref n)
                        if n.missing == ow_core::Missing::NotPorted && !ow_core::notyet::is_partial_writes(&n.what)
                ),
                "load_free refuses unloaded Resource.ResourceContextResolver write-free: {err:?}"
            );
            assert_eq!(vm.defs.load_transitions(), loads_before, "0 loads inside load_free");
            assert!(vm.defs.is_unloaded(&vm.space, ctrl_res_obj));

            // (c1) Outside load_free: unloaded WeaponResourcePoolAttributeContextResolver + unloaded
            //      Resource.ResourceContextResolver load cleanly and resolve the weapon's pool (matching L8 equip_gun).
            set_f(&mut vm, attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(wrp_handle))]));
            let resolved = attrs
                .resolve_context(attr, Some(weap), &mut EvalCx::new(&mut vm))
                .unwrap();
            assert_eq!(resolved, Some(pool), "outside load_free loads cooked resolver + owner resolver and finds weapon pool");
            assert!(!vm.defs.is_unloaded(&vm.space, wrp_handle));
            assert!(!vm.defs.is_unloaded(&vm.space, ctrl_res_obj));

            // (c2) Outside load_free: unloaded ResourcePoolAttributeContextResolver whose resource has no pool loads
            //      resolver + resource and then marks query_pool's LayerAbsent refusal with after_partial_writes.
            set_f(&mut vm, attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(rp_miss_handle))]));
            let loads_before = vm.defs.load_transitions();
            let err = attrs
                .resolve_context(attr, Some(ctrl), &mut EvalCx::new(&mut vm))
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    ow_attr::api::AttrError::NotYet(ref n)
                        if n.missing == ow_core::Missing::LayerAbsent(CREATION_LAYER)
                            && ow_core::notyet::is_partial_writes(&n.what)
                ),
                "LayerAbsent after loading unloaded resolver/resource carries after_partial_writes: {err:?}"
            );
            assert!(vm.defs.load_transitions() > loads_before, "cooked resolver + resource loaded");

            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn off_delete_pool_preflights_shutdown_undefined_struct_param_and_script_call_write_free() {
        run(|| {
            let mut x = fx();
            let (ctrl, mgr) = x.controller_with_manager("Controller");
            let (res, def) = x.resource();
            let (r, _) = x.create(Some(mgr), Some(ctrl), Some(def), false);
            let pool = r.data.unwrap();

            // Define a fresh pool class (no inherited package ShutDown) whose `ShutDown` carries an undefined struct
            // parameter -> must refuse via safe_zero_value BEFORE mutating PoolMaps or ResourcePools[slot].
            let undef_sid = x.vm().space.classes.declare_struct("Test.UndefinedShutdownParam").unwrap();
            let obj_cls = x.vm().find_class("Engine.Object").unwrap();
            let p_guid = ow_object::layout::PropertyDecl::new(
                x.vm().space.names.intern("PoolGUID"),
                PropKind::Byte { enum_: None },
            );
            let p_def = ow_object::layout::PropertyDecl::new(
                x.vm().space.names.intern("Definition"),
                PropKind::Object { class: obj_cls },
            );
            let bad_pool_cls = x
                .vm()
                .space
                .classes
                .define("Test.PoolWithBadShutDown", Some(obj_cls), vec![p_guid, p_def])
                .unwrap();
            let p_extra = ow_object::layout::PropertyDecl::new(
                x.vm().space.names.intern("Extra"),
                PropKind::Struct(undef_sid),
            );
            let sd_decl = ow_vm::api::FunctionDecl::script(
                ow_core::ObjectPath::parse("Test.PoolWithBadShutDown.ShutDown").unwrap(),
            )
            .with_owner(bad_pool_cls)
            .with_params(vec![p_extra]);
            let sd_fn = x.vm().declare_function(sd_decl).unwrap();
            x.vm().declare_method(bad_pool_cls, "ShutDown", None, sd_fn).unwrap();

            // Point a second authoritative manager's slot 0 + PoolMaps[res] at `bad_pool` (Wait: `ResourcePools` holds
            // `Object` in synthetic `Engine.upk` or `ResourcePool`? Use a standalone manager class with `Object[16]`).
            let p_role = ow_object::layout::PropertyDecl::new(
                x.vm().space.names.intern("Role"),
                PropKind::Byte { enum_: None },
            );
            let p_pools = ow_object::layout::PropertyDecl::new(
                x.vm().space.names.intern("ResourcePools"),
                PropKind::Object { class: obj_cls },
            )
            .with_array_dim(16);
            let bad_mgr_cls = x
                .vm()
                .space
                .classes
                .define("Test.ManagerWithBadPool", Some(obj_cls), vec![p_role, p_pools])
                .unwrap();
            let bad_mgr = x
                .vm()
                .space
                .alloc(bad_mgr_cls, "BadMgr", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            x.set(bad_mgr, "Role", Value::Byte(3));
            let bad_pool = x
                .vm()
                .space
                .alloc(bad_pool_cls, "BadPool", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            x.set(bad_pool, "PoolGUID", Value::Byte(r.guid));
            x.set(bad_pool, "Definition", Value::Object(Some(def)));
            let p_slots = x.vm().space.prop(bad_mgr_cls, "ResourcePools").unwrap();
            x.vm()
                .space
                .write(bad_mgr, PropAddr::element(p_slots, 0), Value::Object(Some(bad_pool)))
                .unwrap();
            map_edit(x.vm(), |m| m.set(bad_mgr, res, 0)).unwrap();

            let r_val = x.ref_value(r);
            let writes = x.vm().space.heap.committed_writes();
            let err = x
                .call("ResourcePoolManager.DeletePool", None, vec![Value::Object(Some(bad_mgr)), r_val])
                .unwrap_err();
            assert!(matches!(err, VmError::Script { .. }), "expected Script error for undefined ShutDown param, got {err:?}");
            assert_eq!(x.vm().space.heap.committed_writes(), writes, "zero heap writes on ShutDown preflight failure");
            assert_eq!(
                existing_pool(x.vm(), bad_mgr, res).unwrap().data,
                Some(bad_pool),
                "PoolMaps entry and slot must remain intact when ShutDown preflight fails"
            );
            assert_eq!(existing_pool(x.vm(), mgr, res).unwrap().data, Some(pool));
        });
    }

    #[test]
    fn sol_r1_create_pool_at_index_accepts_scalar_fixed_array_element_out_mgr() {
        run(|| {
            let mut x = fx();
            let owner = x.new_obj("Controller");
            x.set(owner, "Role", Value::Byte(3));
            let (_, def) = x.resource();
            let caller = x.new_obj("MgrArrayCaller");
            let caller_id = x.vm().find_class("Engine.MgrArrayCaller").unwrap();

            // 1. Passing fixed-array element Managers[3] to out Mgr succeeds and writes back into Managers[3].
            let f_arr = x.vm().find_method(caller_id, "CallArrayElem", None).unwrap().unwrap();
            let call = x
                .vm()
                .call(f_arr, Some(caller), vec![Value::Object(Some(owner)), Value::Object(Some(def))])
                .unwrap();
            let Value::Object(Some(made_pool)) = call.ret else {
                panic!("expected created pool, got {:?}", call.ret);
            };
            let mgrs_prop = x.vm().space.prop(caller_id, "Managers").unwrap();
            for i in 0..3 {
                assert_eq!(
                    x.vm().space.read(caller, PropAddr::element(mgrs_prop, i)).unwrap(),
                    &Value::Object(None)
                );
            }
            let spawned_mgr = match x.vm().space.read(caller, PropAddr::element(mgrs_prop, 3)).unwrap() {
                Value::Object(Some(m)) => *m,
                other => panic!("expected Managers[3] written back with spawned manager, got {other:?}"),
            };
            assert_eq!(slot(&x.vm().space, spawned_mgr, 0).unwrap(), Some(made_pool));
            assert_eq!(byte(&x.vm().space, made_pool, "PoolGUID").unwrap(), 7);

            // 2. When out Mgr is already set and unchanged (index 99 returns None), set_out is skipped (0 heap writes).
            x.set(caller, "SingleMgr", Value::Object(Some(spawned_mgr)));
            let f_unch = x.vm().find_method(caller_id, "CallUnchangedOut", None).unwrap().unwrap();
            let writes_before = x.vm().space.heap.committed_writes();
            let call = x
                .vm()
                .call(f_unch, Some(caller), vec![Value::Object(Some(owner)), Value::Object(Some(def))])
                .unwrap();
            assert_eq!(call.ret, Value::Object(None));
            assert_eq!(
                x.vm().space.heap.committed_writes(),
                writes_before,
                "unchanged out Mgr must not perform a redundant heap write"
            );
        });
    }

    #[test]
    fn sol_r1_create_pool_at_index_marks_after_partial_writes_when_existing_mgr_refuses_after_work() {
        run(|| {
            let mut x = fx();
            let (owner, mgr) = x.controller_with_manager("Controller");
            let (res, def) = x.resource();
            // TimedPool.InitializeAuthoritative calls ResetIdleTimer (NotYet without ResetIdleTimerOff).
            // Mgr is ALREADY non-None (not spawned), yet create_pool_at_index allocates the pool, loads TimedPool
            // script code, and writes the slot before refusing -> must carry after_partial_writes.
            let timed_cls = x.vm().find_class("Engine.TimedPool").unwrap();
            x.set(res, "DefaultResourcePoolClass", Value::Class(Some(timed_cls)));
            let err = x
                .call(
                    "ResourcePoolManager.CreatePoolAtIndex",
                    None,
                    vec![
                        Value::Object(Some(mgr)),
                        Value::Object(Some(owner)),
                        Value::Object(Some(def)),
                        Value::Int(0),
                        Value::Byte(1),
                    ],
                )
                .unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if ow_core::notyet::is_partial_writes(&n.what)),
                "refusal after pool alloc/code load on existing Mgr must carry after_partial_writes: {err:?}"
            );
        });
    }

    #[test]
    fn sol_r1_shield_preflight_is_load_free_and_prospective_for_set_current_and_set_health() {
        run(|| {
            // Part A: SetCurrentValue on ShieldResourcePool with an unloaded cooked Definition refuses with 0 loads
            // and 0 heap writes (and no after_partial_writes).
            {
                use ow_defs::DefStore;
                use ow_defs::identity::IdentityPolicy;
                use ow_object::heap::{ObjectSpace, Origin};
                use std::sync::atomic::{AtomicU32, Ordering};

                static NEXT_SHIELD: AtomicU32 = AtomicU32::new(0);

                let mut t = ScriptToy::with_imports(&[
                    "Class",
                    "Function",
                    "State",
                    "ObjectProperty",
                    "ByteProperty",
                    "IntProperty",
                    "FloatProperty",
                    "BoolProperty",
                ]);
                let obj = t.class("Object", 0);
                let actor = t.class("Actor", obj);
                let wi = t.class("WorldInfo", actor);
                t.prop("Float", wi, "TimeSeconds", 0, 0);
                let res_cls = t.class("ResourceDefinition", obj);
                t.prop("Bool", res_cls, "bIntegerOnlyUpdates", 0, 0);
                let def_cls = t.class("ResourcePoolDefinition", obj);
                t.prop("Object", def_cls, "Resource", 0, res_cls);
                let pool_cls = t.class("ResourcePool", obj);
                t.prop("Object", pool_cls, "Definition", 0, def_cls);
                t.prop("Bool", pool_cls, "bIsAuthoritative", 0, 0);
                t.prop("Float", pool_cls, "CurrentValue", 0, 0);
                t.prop("Float", pool_cls, "MinValue", 0, 0);
                t.prop("Float", pool_cls, "MaxValue", 0, 0);
                t.prop("Float", pool_cls, "RateRemainder", 0, 0);
                t.prop("Float", pool_cls, "PoolIdleDelayStartTime", 0, 0);
                t.function(
                    pool_cls,
                    "SetCurrentValue",
                    &[Param::new("Float", "Value")],
                    None,
                    &[],
                    &FunctionSpec::new(NATIVE, "SetCurrentValue"),
                    |_| None,
                );
                let shield_cls = t.class("ShieldResourcePool", pool_cls);
                let holder_cls = t.class("DefHolder", obj);
                t.prop("Object", holder_cls, "Def", 0, def_cls);

                let none = t.none;
                let mut empty = ints(&[0]);
                empty.extend_from_slice(&none);
                let res_exp = t.p.add_export(res_cls, "Res_Cooked", empty);
                let mut def_bytes = ints(&[0]);
                def_bytes.extend(t.p.object_tag("Resource", res_exp));
                def_bytes.extend_from_slice(&none);
                let def_exp = t.p.add_export(def_cls, "PoolDef_Cooked", def_bytes);
                let mut holder_bytes = ints(&[0]);
                holder_bytes.extend(t.p.object_tag("Def", def_exp));
                holder_bytes.extend_from_slice(&none);
                t.p.add_export(holder_cls, "Holder", holder_bytes);
                let bytes = t.p.build();

                let dir = std::env::temp_dir().join(format!(
                    "ow-world-pools-shield-loadfree-{}-{}",
                    std::process::id(),
                    NEXT_SHIELD.fetch_add(1, Ordering::Relaxed)
                ));
                let _ = std::fs::remove_dir_all(&dir);
                let defs = DefStore::from_synthetic(
                    &dir,
                    &[("Engine.upk", &bytes)],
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
                let actor_id = vm.find_class("Engine.Actor").unwrap();
                let wi_id = vm.find_class("Engine.WorldInfo").unwrap();
                let wi_obj = vm.space.alloc(wi_id, "WorldInfo_0", None, Origin::Runtime).unwrap();
                let actors = vm.add_service(crate::actors::Actors::new(actor_id)).unwrap();
                actors.borrow_mut().place_world_info(wi_obj).unwrap();
                crate::query::install(&mut vm).unwrap();
                Pack.register(&mut vm).unwrap();

                fn noop_hook(_vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
                    Ok(())
                }
                vm.add_service(ShieldPostStampHookOff(noop_hook)).unwrap();

                let holder = vm
                    .defs
                    .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.Holder").unwrap())
                    .unwrap()
                    .unwrap();
                let unloaded_def = object(&vm.space, holder, "Def").unwrap().unwrap();
                assert!(vm.defs.is_unloaded(&vm.space, unloaded_def));

                let shield_id = vm.find_class("Engine.ShieldResourcePool").unwrap();
                let shield = vm.space.alloc(shield_id, "Shield_0", None, Origin::Runtime).unwrap();
                set_field(&mut vm.space, shield, "bIsAuthoritative", Value::Bool(true)).unwrap();
                set_field(&mut vm.space, shield, "MaxValue", Value::Float(100.0)).unwrap();
                set_field(&mut vm.space, shield, "CurrentValue", Value::Float(50.0)).unwrap();
                set_field(&mut vm.space, shield, "Definition", Value::Object(Some(unloaded_def))).unwrap();

                let before = Counters::read(&vm);
                let err = set_current(&mut vm, shield, 25.0).unwrap_err();
                assert!(
                    matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)),
                    "unloaded shield Definition must refuse load-free with NotRead: {err:?}"
                );
                assert_eq!(Counters::read(&vm), before, "0 heap writes and 0 DefStore loads on shield preflight");
                assert!(vm.defs.is_unloaded(&vm.space, unloaded_def), "Definition must remain unloaded");
                let _ = shield_cls;
                let _ = std::fs::remove_dir_all(&dir);
            }

            // Part B: Pawn.SetHealth runs prospective shield preflight BEFORE writing the pawn's HealthPool cache.
            {
                let mut x = fx();
                fn noop_hook(_vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
                    Ok(())
                }
                fn refuse_prospective_zero(_vm: &Vm, _pool: ObjRef, prospective: Option<f32>) -> Result<(), VmError> {
                    if prospective == Some(0.0) {
                        return Err(NotYet::not_read("prospective zero refused", GAPS_RECORD).into());
                    }
                    Ok(())
                }
                x.vm().add_service(ShieldPostStampHookOff(noop_hook)).unwrap();
                x.vm().add_service(ShieldHookPreflightOff(refuse_prospective_zero)).unwrap();

                let (ctrl, mgr) = x.controller_with_manager("Controller");
                let shield = x.pool("ShieldResourcePool");
                x.setf(shield, "MaxValue", 100.0);
                x.setf(shield, "CurrentValue", 50.0);
                x.set(shield, "PoolGUID", Value::Byte(4));
                set_slot(&mut x.vm().space, mgr, 0, Some(shield)).unwrap();

                // Pawn holds an UNCACHED HealthPool reference (Data == None) pointing to the ShieldResourcePool.
                let pawn = x.new_obj("Pawn");
                x.set(pawn, "Controller", Value::Object(Some(ctrl)));
                let uncached = x.ref_value(PoolRef::new(Some(mgr), 0, 4, None));
                x.set(pawn, "HealthPool", uncached);

                let before = Counters::read(x.vm());
                // SetHealth(0.5) floors to 0.0; prospective 0.0 triggers preflight refusal BEFORE caching HealthPool.
                let err = x
                    .call("Pawn.SetHealth", Some(pawn), vec![Value::Float(0.5)])
                    .unwrap_err();
                assert!(
                    matches!(err, VmError::NotYet(ref n) if n.what.contains("prospective zero refused") && !ow_core::notyet::is_partial_writes(&n.what)),
                    "expected prospective shield preflight refusal, got {err:?}"
                );
                assert_eq!(Counters::read(x.vm()), before, "0 heap writes on Pawn.SetHealth prospective refusal");
                let cached_after = x.read(&x.get(pawn, "HealthPool"));
                assert_eq!(cached_after.data, None, "HealthPool.Data cache must NOT be written on preflight refusal");
                assert_eq!(x.f(shield, "CurrentValue"), 50.0);
            }
        });
    }

    #[test]
    fn sol_r1_shield_set_current_requires_shield_post_stamp_hook_not_reset_idle_fallback() {
        run(|| {
            static RESET_CALLS: AtomicU32 = AtomicU32::new(0);
            RESET_CALLS.store(0, Ordering::SeqCst);
            fn reset_hook(_vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
                RESET_CALLS.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }

            let mut x = fx();
            // Install ONLY ResetIdleTimerOff — do NOT install ShieldPostStampHookOff.
            x.vm().add_service(ResetIdleTimerOff(reset_hook)).unwrap();

            let shield = x.pool("ShieldResourcePool");
            x.setf(shield, "MaxValue", 100.0);
            x.setf(shield, "CurrentValue", 10.0);

            let before = Counters::read(x.vm());
            let err = x
                .call("ResourcePool.SetCurrentValue", Some(shield), vec![Value::Float(42.0)])
                .unwrap_err();
            assert!(
                matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("Off handler not installed")),
                "SetCurrentValue must refuse when only ResetIdleTimerOff is installed: {err:?}"
            );
            assert_eq!(Counters::read(x.vm()), before, "0 heap writes when ShieldPostStampHookOff is absent");
            assert_eq!(x.f(shield, "CurrentValue"), 10.0);
            assert_eq!(RESET_CALLS.load(Ordering::SeqCst), 0, "ResetIdleTimerOff must not be called as fallback");
        });
    }

    #[test]
    fn sol_r1_query_pool_dispatches_registered_subclass_of_stock_resolver_to_registry() {
        run(|| {
            use ow_attr::api::{AttrError, ContextResolver, ReadOnlyAttrWorld};

            struct SubclassControllerResolver {
                redirect: Rc<RefCell<Option<ObjRef>>>,
            }
            impl ContextResolver for SubclassControllerResolver {
                fn resolve(
                    &self,
                    _sys: &AttributeSystem,
                    _resolver: ObjRef,
                    _attr: ObjRef,
                    _source: Option<ObjRef>,
                    _cx: &mut EvalCx<'_>,
                ) -> Result<Option<ObjRef>, AttrError> {
                    Ok(*self.redirect.borrow())
                }

                fn resolve_read_only(
                    &self,
                    _sys: &AttributeSystem,
                    _resolver: ObjRef,
                    _attr: ObjRef,
                    _source: Option<ObjRef>,
                    _world: &dyn ReadOnlyAttrWorld,
                ) -> Result<Option<ObjRef>, AttrError> {
                    Ok(*self.redirect.borrow())
                }
            }

            let redirect = Rc::new(RefCell::new(None));
            let sys = AttributeSystem::standard()
                .unwrap()
                .with_context_resolver(
                    "Test.CustomControllerResolver",
                    SubclassControllerResolver {
                        redirect: Rc::clone(&redirect),
                    },
                )
                .unwrap();
            let mut x = fx_mode_with_attrs(ParityMode::Off, Rc::new(sys));

            let base_ctrl_res = x.vm().find_class("Engine.ControllerAttributeContextResolver").unwrap();
            let sub_cls = x
                .vm()
                .space
                .classes
                .define("Test.CustomControllerResolver", Some(base_ctrl_res), vec![])
                .unwrap();
            let sub_resolver = x
                .vm()
                .space
                .alloc(sub_cls, "SubCtrlRes_0", None, ow_object::heap::Origin::Runtime)
                .unwrap();

            let (ctrl_a, _mgr_a) = x.controller_with_manager("Controller");
            let (ctrl_b, mgr_b) = x.controller_with_manager("Controller");
            *redirect.borrow_mut() = Some(ctrl_b);

            let (res, def) = x.resource();
            x.set(res, "ResourceContextResolver", Value::Object(Some(sub_resolver)));
            let (pool_b, _) = x.create(Some(mgr_b), Some(ctrl_b), Some(def), false);

            // Querying with ctrl_a must dispatch to the registered subclass resolver (-> ctrl_b -> pool_b),
            // NOT get hijacked by the stock Engine.ControllerAttributeContextResolver path (-> ctrl_a -> miss).
            assert_eq!(
                x.vm()
                    .engine_query(EngineQuery::ResourcePool { resource: res }, ctrl_a)
                    .unwrap(),
                pool_b.data
            );
        });
    }

    #[test]
    fn sol_r1_query_pool_refuses_mutable_only_custom_resolver_through_read_only_boundary() {
        run(|| {
            use ow_attr::api::{AttrError, ContextResolver};

            struct MutableOnlyResolver;
            impl ContextResolver for MutableOnlyResolver {
                fn resolve(
                    &self,
                    _sys: &AttributeSystem,
                    _resolver: ObjRef,
                    _attr: ObjRef,
                    source: Option<ObjRef>,
                    _cx: &mut EvalCx<'_>,
                ) -> Result<Option<ObjRef>, AttrError> {
                    Ok(source)
                }
                // Deliberately does NOT override `resolve_read_only`.
            }

            let sys = AttributeSystem::standard()
                .unwrap()
                .with_context_resolver("Test.MutableOnlyResolver", MutableOnlyResolver)
                .unwrap();
            let mut x = fx_mode_with_attrs(ParityMode::Off, Rc::new(sys));

            let obj_cls = x.vm().find_class("Engine.Object").unwrap();
            let mut_cls = x
                .vm()
                .space
                .classes
                .define("Test.MutableOnlyResolver", Some(obj_cls), vec![])
                .unwrap();
            let mut_resolver = x
                .vm()
                .space
                .alloc(mut_cls, "MutRes_0", None, ow_object::heap::Origin::Runtime)
                .unwrap();
            let (ctrl, _mgr) = x.controller_with_manager("Controller");
            let (res, _) = x.resource();
            x.set(res, "ResourceContextResolver", Value::Object(Some(mut_resolver)));

            let before = Counters::read(x.vm());
            let err = x
                .vm()
                .engine_query(EngineQuery::ResourcePool { resource: res }, ctrl)
                .unwrap_err();
            assert!(
                matches!(
                    err,
                    AttrError::NotYet(ref n)
                        if n.missing == Missing::NotPorted && n.what.contains("requires mutable world access")
                ),
                "mutable-only custom resolver must refuse via ReadOnlyAttrWorld boundary: {err:?}"
            );
            assert_eq!(Counters::read(x.vm()), before, "0 writes / 0 loads on read-only resolver refusal");
        });
    }

    #[test]
    fn sol_r1_world_query_does_not_leak_via_rc_cycle_in_off_or_reference() {
        run(|| {
            for mode in [ParityMode::Off, ParityMode::Reference] {
                let mut x = fx_mode(mode);
                let query_weak = {
                    let q = x.vm().service::<crate::query::WorldQuery>().unwrap();
                    Rc::downgrade(&q)
                };
                assert!(query_weak.upgrade().is_some(), "WorldQuery is live while World is alive ({mode:?})");
                drop(x);
                assert!(
                    query_weak.upgrade().is_none(),
                    "WorldQuery must drop cleanly without an Rc cycle ({mode:?})"
                );
            }
        });
    }

    #[test]
    fn sol_r2_query_pool_off_succeeds_for_stock_actor_resolver() {
        run(|| {
            let sys = AttributeSystem::standard().unwrap();
            let mut x = fx_mode_with_attrs(ParityMode::Off, Rc::new(sys));

            let obj_cls = x.vm().find_class("Engine.Object").unwrap();
            let actor_res_cls = x
                .vm()
                .space
                .classes
                .define("GearboxFramework.ActorAttributeContextResolver", Some(obj_cls), vec![])
                .unwrap();
            let actor_resolver = x
                .vm()
                .space
                .alloc(actor_res_cls, "ActorRes_0", None, ow_object::heap::Origin::Runtime)
                .unwrap();

            let (ctrl, mgr) = x.controller_with_manager("Controller");
            let (res, def) = x.resource();
            x.set(res, "ResourceContextResolver", Value::Object(Some(actor_resolver)));
            let (pool, _) = x.create(Some(mgr), Some(ctrl), Some(def), false);

            let before = Counters::read(x.vm());
            let found = x
                .vm()
                .engine_query(EngineQuery::ResourcePool { resource: res }, ctrl)
                .unwrap();
            assert_eq!(found, pool.data, "stock ActorAttributeContextResolver must resolve live pool in Off mode");
            assert_eq!(Counters::read(x.vm()), before, "0 heap writes / 0 loads on stock read-only resolver");
        });
    }

    #[test]
    fn sol_r2_query_pool_off_succeeds_for_player_controller_resolver_on_resident_metadata() {
        run(|| {
            use ow_package::testkit::reflect::{
                CLASS_INTERFACE, ClassBodySpec, Declarations, PropSpec, class_body,
            };

            let dir = std::env::temp_dir().join(format!(
                "ow-world-pools-pc-ro-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);

            // Synthetic Engine.upk with real decoded class bodies (matching real BL2 code packages so
            // CodeIndex::implements_resolved_chain evaluates the interface table rather than structural fallback).
            let mut e = Declarations::with_imports(&[
                "Class",
                "Function",
                "StructProperty",
                "ObjectProperty",
                "ByteProperty",
            ]);
            let obj_body = class_body(&mut e.p, &ClassBodySpec::new(0, 1, 2));
            let obj = e.p.add_export(0, "Object", obj_body);
            e.default_object(obj, "Object");
            let actor = e.real_class("Actor", obj, obj, 2, &[], None);
            e.prop("Byte", actor, "Role", 0);
            let mgr_cls_exp = e.real_class("ResourcePoolManager", actor, obj, 2, &[], None);
            let pool_cls_exp = e.real_class("ResourcePool", obj, obj, 2, &[], None);
            e.prop_with(&PropSpec {
                kind: "Object".into(),
                owner: mgr_cls_exp,
                name: "ResourcePools".into(),
                dim: 16,
                type_ref: pool_cls_exp,
                ..PropSpec::new("Object", mgr_cls_exp, "ResourcePools")
            });
            let ctrl_cls_exp = e.real_class("Controller", actor, obj, 2, &[], None);
            e.prop("Object", ctrl_cls_exp, "ResourcePoolManager", mgr_cls_exp);
            let res_cls_exp = e.real_class("ResourceDefinition", obj, obj, 2, &[], None);
            e.prop("Object", res_cls_exp, "ResourceContextResolver", obj);
            let engine_bytes = e.build();

            // Synthetic WillowGame.upk declaring IPlayerBehavior, IPlayerMaster, PlayerControllerAttributeContextResolver,
            // and two Controller subclasses implementing IPlayerBehavior (one resolved at set-up, one left unresolved).
            let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty", "ObjectProperty"]);
            let engine_pkg = d.p.add_import("Core", "Package", 0, "Engine");
            let object_imp = d.p.add_import("Core", "Class", engine_pkg, "Object");
            let ctrl_imp = d.p.add_import("Core", "Class", engine_pkg, "Controller");
            let base_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
            let base = d.p.add_export(0, "TestIfaceBase", base_body);
            d.default_object(base, "TestIfaceBase");
            let behavior = d.real_class("IPlayerBehavior", base, base, 2 | CLASS_INTERFACE, &[], None);
            let _master = d.real_class("IPlayerMaster", base, base, 2 | CLASS_INTERFACE, &[], None);
            d.real_class("PlayerControllerAttributeContextResolver", object_imp, object_imp, 2, &[], None);
            d.real_class("TestBehaviorCtrl", ctrl_imp, object_imp, 2, &[behavior], None);
            d.real_class("TestUnresolvedCtrl", ctrl_imp, object_imp, 2, &[behavior], None);
            let willow_bytes = d.build();

            let defs = DefStore::from_synthetic(
                &dir,
                &[("Engine.upk", &engine_bytes), ("WillowGame.upk", &willow_bytes)],
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .unwrap();
            let attrs = Rc::new(AttributeSystem::standard().unwrap());
            let vm = Vm::new(ObjectSpace::new(), defs, attrs, ParityMode::Off);
            let mut w = World::new(vm, BalanceState::new(snapshot()), &[&natives_core::Pack]).unwrap();

            // Load interface & controller classes, and resolve interface table ONLY on TestBehaviorCtrl.
            let _ = w.vm.find_class("WillowGame.IPlayerBehavior").unwrap();
            let _ = w.vm.find_class("WillowGame.IPlayerMaster").unwrap();
            let pc_res_cls = w
                .vm
                .find_class("WillowGame.PlayerControllerAttributeContextResolver")
                .unwrap();
            let resolved_cls = w.vm.find_class("WillowGame.TestBehaviorCtrl").unwrap();
            let unresolved_cls = w.vm.find_class("WillowGame.TestUnresolvedCtrl").unwrap();
            {
                let key = w.vm.defs.code().key_of(resolved_cls).unwrap();
                let (code, store) = w.vm.defs.code_mut();
                assert!(code.resolve_interfaces(store, key) > 0);
            }

            let pc_resolver = ow_vm::interp::instantiate_from_defaults(&mut w.vm, pc_res_cls).unwrap();
            let resolved_ctrl = ow_vm::interp::instantiate_from_defaults(&mut w.vm, resolved_cls).unwrap();
            let mgr_cls = w.vm.find_class("Engine.ResourcePoolManager").unwrap();
            let mgr = ow_vm::interp::instantiate_from_defaults(&mut w.vm, mgr_cls).unwrap();
            set_field(&mut w.vm.space, resolved_ctrl, "ResourcePoolManager", Value::Object(Some(mgr))).unwrap();

            let res_cls = w.vm.find_class("Engine.ResourceDefinition").unwrap();
            let res = ow_vm::interp::instantiate_from_defaults(&mut w.vm, res_cls).unwrap();
            set_field(&mut w.vm.space, res, "ResourceContextResolver", Value::Object(Some(pc_resolver))).unwrap();
            let pool_cls = w.vm.find_class("Engine.ResourcePool").unwrap();
            let pool = ow_vm::interp::instantiate_from_defaults(&mut w.vm, pool_cls).unwrap();
            set_slot(&mut w.vm.space, mgr, 0, Some(pool)).unwrap();
            w.vm.service::<PoolMaps>().unwrap().borrow_mut().set(mgr, res, 0);

            // 1. Resident resolved interface metadata succeeds load-free and write-free.
            let before = Counters::read(&w.vm);
            let found = w
                .vm
                .engine_query(EngineQuery::ResourcePool { resource: res }, resolved_ctrl)
                .unwrap();
            assert_eq!(
                found,
                Some(pool),
                "PlayerControllerAttributeContextResolver must resolve live pool on resident interface metadata"
            );
            assert_eq!(Counters::read(&w.vm), before, "0 heap writes / 0 loads on resident PlayerController query");

            // 2. Unresolved interface table entry refuses LayerAbsent("ow-defs") load-free without mutating DefStore.
            let unresolved_ctrl = ow_vm::interp::instantiate_from_defaults(&mut w.vm, unresolved_cls).unwrap();
            let before_unres = Counters::read(&w.vm);
            let err = w
                .vm
                .engine_query(EngineQuery::ResourcePool { resource: res }, unresolved_ctrl)
                .unwrap_err();
            assert!(
                matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::LayerAbsent("ow-defs") && n.what.contains("unresolved entry")),
                "unresolved interface entry must refuse LayerAbsent(\"ow-defs\") load-free, got {err:?}"
            );
            assert_eq!(Counters::read(&w.vm), before_unres, "0 heap writes / 0 loads on unresolved interface refusal");

            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn sol_r2_set_health_prepares_once_before_caching_and_marks_post_cache_failure() {
        run(|| {
            // Part A: ShieldHookPreflightOff accepts uncached HealthPool.Data == None and would refuse if re-run after
            // caching. Pawn.SetHealth must prepare ONCE before caching and commit without re-running preflight.
            {
                static PREFLIGHT_CALLS: AtomicU32 = AtomicU32::new(0);
                static POST_STAMP_CALLS: AtomicU32 = AtomicU32::new(0);
                static TARGET_PAWN: std::sync::Mutex<Option<ObjRef>> = std::sync::Mutex::new(None);
                PREFLIGHT_CALLS.store(0, Ordering::SeqCst);
                POST_STAMP_CALLS.store(0, Ordering::SeqCst);

                fn preflight_requires_uncached(
                    vm: &Vm,
                    _pool: ObjRef,
                    _prospective: Option<f32>,
                ) -> Result<(), VmError> {
                    PREFLIGHT_CALLS.fetch_add(1, Ordering::SeqCst);
                    let pawn = TARGET_PAWN.lock().unwrap().expect("pawn set");
                    let v = field(&vm.space, pawn, "HealthPool")?;
                    let r = read_ref(&vm.space, &v)?;
                    if r.data.is_some() {
                        return Err(NotYet::not_read(
                            "preflight unexpectedly re-ran after HealthPool.Data was cached",
                            GAPS_RECORD,
                        )
                        .into());
                    }
                    Ok(())
                }
                fn count_post_stamp(_vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
                    POST_STAMP_CALLS.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }

                let mut x = fx();
                x.vm().add_service(ShieldPostStampHookOff(count_post_stamp)).unwrap();
                x.vm()
                    .add_service(ShieldHookPreflightOff(preflight_requires_uncached))
                    .unwrap();

                let (ctrl, mgr) = x.controller_with_manager("Controller");
                let shield = x.pool("ShieldResourcePool");
                x.setf(shield, "MaxValue", 100.0);
                x.setf(shield, "CurrentValue", 50.0);
                x.set(shield, "PoolGUID", Value::Byte(9));
                set_slot(&mut x.vm().space, mgr, 0, Some(shield)).unwrap();

                let pawn = x.new_obj("Pawn");
                x.set(pawn, "Controller", Value::Object(Some(ctrl)));
                let uncached = x.ref_value(PoolRef::new(Some(mgr), 0, 9, None));
                x.set(pawn, "HealthPool", uncached);
                *TARGET_PAWN.lock().unwrap() = Some(pawn);

                x.call("Pawn.SetHealth", Some(pawn), vec![Value::Float(42.0)]).unwrap();
                assert_eq!(PREFLIGHT_CALLS.load(Ordering::SeqCst), 1, "preflight must run exactly once before caching");
                assert_eq!(POST_STAMP_CALLS.load(Ordering::SeqCst), 1, "post-stamp hook must run once");
                assert_eq!(x.read(&x.get(pawn, "HealthPool")).data, Some(shield), "HealthPool.Data must be cached");
                assert_eq!(x.f(shield, "CurrentValue"), 42.0);
            }

            // Part B: A failure after caching HealthPool (inside ShieldPostStampHookOff) must carry after_partial_writes.
            {
                fn failing_post_stamp(_vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
                    Err(NotYet::not_read("post-stamp shield failure", GAPS_RECORD).into())
                }

                let mut x = fx();
                x.vm().add_service(ShieldPostStampHookOff(failing_post_stamp)).unwrap();

                let (ctrl, mgr) = x.controller_with_manager("Controller");
                let shield = x.pool("ShieldResourcePool");
                x.setf(shield, "MaxValue", 100.0);
                x.setf(shield, "CurrentValue", 50.0);
                x.set(shield, "PoolGUID", Value::Byte(10));
                set_slot(&mut x.vm().space, mgr, 0, Some(shield)).unwrap();

                let pawn = x.new_obj("Pawn");
                x.set(pawn, "Controller", Value::Object(Some(ctrl)));
                let uncached = x.ref_value(PoolRef::new(Some(mgr), 0, 10, None));
                x.set(pawn, "HealthPool", uncached);

                let err = x
                    .call("Pawn.SetHealth", Some(pawn), vec![Value::Float(25.0)])
                    .unwrap_err();
                assert!(
                    matches!(
                        err,
                        VmError::NotYet(ref n)
                            if ow_core::notyet::is_partial_writes(&n.what)
                                && n.what.contains("post-stamp shield failure")
                    ),
                    "post-cache-write failure in Pawn.SetHealth must carry after_partial_writes: {err:?}"
                );
                assert_eq!(x.read(&x.get(pawn, "HealthPool")).data, Some(shield));
                assert_eq!(x.f(shield, "CurrentValue"), 25.0);
            }
        });
    }

    #[test]
    fn sol_r3_set_health_reference_caches_pool_before_world_time_failure() {
        run(|| {
            for mode in [ParityMode::Reference, ParityMode::Off] {
                let mut x = fx_mode(mode);
                let (ctrl, mgr) = x.controller_with_manager("Controller");
                let pool = x.pool("ResourcePool");
                x.setf(pool, "MaxValue", 100.0);
                x.setf(pool, "CurrentValue", 50.0);
                x.set(pool, "PoolGUID", Value::Byte(7));
                set_slot(&mut x.vm().space, mgr, 0, Some(pool)).unwrap();

                let pawn = x.new_obj("Pawn");
                x.set(pawn, "Controller", Value::Object(Some(ctrl)));
                let uncached = x.ref_value(PoolRef::new(Some(mgr), 0, 7, None));
                x.set(pawn, "HealthPool", uncached);

                // Break WorldInfo.TimeSeconds so world_time(vm) fails when reading it.
                let wi = x.wi;
                x.vm().space.heap.get_mut(wi).unwrap().slots.clear();

                let before_writes = x.vm().space.heap.committed_writes();
                let err = x
                    .call("Pawn.SetHealth", Some(pawn), vec![Value::Float(42.0)])
                    .unwrap_err();
                assert!(matches!(err, VmError::Heap(_)), "{mode:?}: expected TimeSeconds read error, got {err:?}");
                if mode == ParityMode::Reference {
                    assert_eq!(
                        x.read(&x.get(pawn, "HealthPool")).data,
                        Some(pool),
                        "ParityMode::Reference must preserve cache-first order (HealthPool.Data populated before TimeSeconds failure)"
                    );
                } else {
                    assert_eq!(
                        x.read(&x.get(pawn, "HealthPool")).data,
                        None,
                        "ParityMode::Off must leave HealthPool.Data uncached when prepare_set_current fails on TimeSeconds"
                    );
                    assert_eq!(x.vm().space.heap.committed_writes(), before_writes);
                }
            }
        });
    }

    #[test]
    fn sol_r3_read_only_property_hops_check_residency_and_preserve_class_exits() {
        use ow_object::heap::Origin;
        run(|| {
            let mut x = fx_mode_with_attrs(ParityMode::Off, Rc::new(AttributeSystem::standard().unwrap()));
            let obj_cls = x.vm().find_class("Engine.Object").unwrap();
            let pawn_cls = x.vm().find_class("Engine.Pawn").unwrap();
            let actor_cls = x.vm().find_class("Engine.Actor").unwrap();
            let weapon_cls = x
                .vm()
                .space
                .classes
                .define("Engine.Weapon", Some(actor_cls), Vec::new())
                .unwrap();
            let weapon_res_cls = x
                .vm()
                .space
                .classes
                .define("Engine.WeaponAttributeContextResolver", Some(obj_cls), Vec::new())
                .unwrap();
            let offhand_res_cls = x
                .vm()
                .space
                .classes
                .define("Engine.OffHandWeaponAttributeContextResolver", Some(obj_cls), Vec::new())
                .unwrap();
            let ctrl_res_cls = x.vm().find_class("Engine.ControllerAttributeContextResolver").unwrap();

            let weapon_res = x.vm().space.alloc(weapon_res_cls, "WeaponRes", None, Origin::Runtime).unwrap();
            let offhand_res = x.vm().space.alloc(offhand_res_cls, "OffHandRes", None, Origin::Runtime).unwrap();
            let ctrl_res = x.vm().space.alloc(ctrl_res_cls, "CtrlRes", None, Origin::Runtime).unwrap();

            // 1. Resident controller pointing to an unloaded/slotless Pawn via Controller.Pawn:
            //    Weapon & OffHandWeapon resolvers must refuse load-free with NotRead (NOT HeapError::SlotMissing).
            let (ctrl, _mgr) = x.controller_with_manager("Controller");
            let slotless_pawn = x
                .vm()
                .space
                .alloc_stand_in(pawn_cls, "UnloadedPawn", Origin::Default { class: pawn_cls })
                .unwrap();
            x.set(ctrl, "Pawn", Value::Object(Some(slotless_pawn)));

            for (label, resolver_obj) in [("Weapon", weapon_res), ("OffHandWeapon", offhand_res)] {
                let res = x.new_obj("ResourceDefinition");
                x.set(res, "ResourceContextResolver", Value::Object(Some(resolver_obj)));
                let before = Counters::read(x.vm());
                let err = x
                    .vm()
                    .engine_query(EngineQuery::ResourcePool { resource: res }, ctrl)
                    .unwrap_err();
                assert!(
                    matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("unloaded or slotless")),
                    "{label}: expected load-free NotRead on unloaded intermediate Pawn, got {err:?}"
                );
                assert_eq!(Counters::read(x.vm()), before, "{label}: 0 writes and 0 loads on refusal");
            }

            // 2. Resident Actor pointing to an unloaded/slotless Instigator via Actor.Instigator:
            //    ControllerAttributeContextResolver must refuse load-free with NotRead (NOT SlotMissing).
            let actor = x.new_obj("Actor");
            x.set(actor, "Instigator", Value::Object(Some(slotless_pawn)));
            let res_ctrl = x.new_obj("ResourceDefinition");
            x.set(res_ctrl, "ResourceContextResolver", Value::Object(Some(ctrl_res)));
            let before = Counters::read(x.vm());
            let err = x
                .vm()
                .engine_query(EngineQuery::ResourcePool { resource: res_ctrl }, actor)
                .unwrap_err();
            assert!(
                matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("unloaded or slotless")),
                "Controller hop: expected load-free NotRead on unloaded Instigator, got {err:?}"
            );
            assert_eq!(Counters::read(x.vm()), before, "Controller hop: 0 writes and 0 loads");

            // 3. Class-only early exits preserved without touching slots:
            //    (a) unloaded/slotless Weapon under WeaponAttributeContextResolver resolves to itself (then non-provider -> Ok(None));
            //    (b) unloaded/slotless non-Actor under ControllerAttributeContextResolver returns Ok(None).
            let slotless_weapon = x
                .vm()
                .space
                .alloc_stand_in(weapon_cls, "UnloadedWeapon", Origin::Default { class: weapon_cls })
                .unwrap();
            let res_wpn = x.new_obj("ResourceDefinition");
            x.set(res_wpn, "ResourceContextResolver", Value::Object(Some(weapon_res)));
            let before_w = Counters::read(x.vm());
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_wpn }, slotless_weapon).unwrap(),
                None,
                "Weapon class-only early exit must not fail on slotless Weapon"
            );
            assert_eq!(Counters::read(x.vm()), before_w);

            let slotless_obj = x
                .vm()
                .space
                .alloc_stand_in(obj_cls, "UnloadedThing", Origin::Default { class: obj_cls })
                .unwrap();
            let before_o = Counters::read(x.vm());
            assert_eq!(
                x.vm().engine_query(EngineQuery::ResourcePool { resource: res_ctrl }, slotless_obj).unwrap(),
                None,
                "Controller non-Actor class-only exit must return Ok(None) without failing on slotless Object"
            );
            assert_eq!(Counters::read(x.vm()), before_o);
        });
    }

    #[test]
    fn sol_r3_read_only_player_controller_dispatches_explicit_handler_and_refuses_unpaired() {
        use ow_object::heap::Origin;
        run(|| {
            // Helper: build a World with a registered PlayerControllerAttributeContextResolver, a mapped controller
            // holding a pool, and custom WorldQuery PlayerController registration.
            let build_world = |with_read_only: bool| {
                let dir = std::env::temp_dir().join(format!(
                    "ow-pools-sol-r3-pc-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                let _ = std::fs::remove_dir_all(&dir);
                let bytes = package();
                let willow = willow_package();
                let defs = DefStore::from_synthetic(
                    &dir,
                    &[("Engine.upk", &bytes), ("WillowGame.upk", &willow)],
                    IdentityPolicy::FirstInScanOrder,
                    ParityMode::Off,
                )
                .unwrap();
                let attrs = Rc::new(AttributeSystem::standard().unwrap());
                let mut vm = Vm::new(ObjectSpace::new(), defs, attrs, ParityMode::Off);
                let obj_cls = vm.find_class("Engine.Object").unwrap();
                let pc_res_cls = vm
                    .space
                    .classes
                    .define("WillowGame.PlayerControllerAttributeContextResolver", Some(obj_cls), Vec::new())
                    .unwrap();
                let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
                let mgr_cls = vm.find_class("Engine.ResourcePoolManager").unwrap();
                let pool_cls = vm.find_class("Engine.ResourcePool").unwrap();
                let res_cls = vm.find_class("Engine.ResourceDefinition").unwrap();

                let query = crate::query::install(&mut vm).unwrap();
                let actor_cls = vm.find_class("Engine.Actor").unwrap();
                let _actors = vm.add_service(Actors::new(actor_cls)).unwrap();
                super::Pack.register(&mut vm).unwrap();

                let source = vm.space.alloc(obj_cls, "Source", None, Origin::Runtime).unwrap();
                let mapped_ctrl = vm.space.alloc(ctrl_cls, "MappedCtrl", None, Origin::Runtime).unwrap();
                let mgr = vm.space.alloc(mgr_cls, "Mgr", None, Origin::Runtime).unwrap();
                let pool = vm.space.alloc(pool_cls, "Pool", None, Origin::Runtime).unwrap();
                let res = vm.space.alloc(res_cls, "Res", None, Origin::Runtime).unwrap();
                let pc_res = vm.space.alloc(pc_res_cls, "PcRes", None, Origin::Runtime).unwrap();

                set_field(&mut vm.space, mapped_ctrl, "ResourcePoolManager", Value::Object(Some(mgr))).unwrap();
                set_field(&mut vm.space, res, "ResourceContextResolver", Value::Object(Some(pc_res))).unwrap();
                set_slot(&mut vm.space, mgr, 0, Some(pool)).unwrap();
                vm.service::<PoolMaps>().unwrap().borrow_mut().set(mgr, res, 0);

                let ord: crate::query::QueryFn = Rc::new(move |_, s, _| {
                    Ok((s == source).then_some(mapped_ctrl))
                });
                if with_read_only {
                    let ro: crate::query::ReadOnlyQueryFn = Rc::new(move |_, s, _, _| {
                        Ok((s == source).then_some(mapped_ctrl))
                    });
                    query
                        .borrow_mut()
                        .register_with_read_only(QueryKind::PlayerController, ord, ro)
                        .unwrap();
                } else {
                    query.borrow_mut().register(QueryKind::PlayerController, ord).unwrap();
                }
                (vm, dir, source, res, pool)
            };

            // Part A: custom handler registered WITH read-only counterpart honors the mapped controller's pool.
            {
                let (mut vm, dir, source, res, pool) = build_world(true);
                let before = Counters::read(&vm);
                let found = vm
                    .engine_query(EngineQuery::ResourcePool { resource: res }, source)
                    .unwrap();
                assert_eq!(
                    found,
                    Some(pool),
                    "nested read-only PlayerController query must dispatch explicit read-only handler"
                );
                assert_eq!(Counters::read(&vm), before, "0 writes / 0 loads");
                let _ = std::fs::remove_dir_all(&dir);
            }

            // Part B: custom handler registered WITHOUT read-only counterpart returns typed NotPorted refusal.
            {
                let (mut vm, dir, source, res, _pool) = build_world(false);
                let before = Counters::read(&vm);
                let err = vm
                    .engine_query(EngineQuery::ResourcePool { resource: res }, source)
                    .unwrap_err();
                assert!(
                    matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what.contains("no read-only implementation")),
                    "unpaired PlayerController handler must refuse NotPorted, got {err:?}"
                );
                assert_eq!(Counters::read(&vm), before, "0 writes / 0 loads");
                let _ = std::fs::remove_dir_all(&dir);
            }
        });
    }

    #[test]
    fn sol_r2_read_only_proficiency_and_status_effects_dispatch_through_resource_pool() {
        use ow_object::heap::Origin;
        use ow_object::layout::PropertyDecl;
        use ow_package::testkit::reflect::{CLASS_INTERFACE, ClassBodySpec, Declarations, class_body};

        run(|| {
            let status_willow_pkg = || {
                let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty"]);
                let base_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
                let base = d.p.add_export(0, "TestBase", base_body);
                d.default_object(base, "TestBase");
                let iface = d.real_class("IStatusEffectTarget", base, base, 2 | CLASS_INTERFACE, &[], None);
                d.real_class("StatusEffectsComponent", base, base, 2, &[], None);
                d.real_class("StatusTargetActor", base, base, 2, &[iface], None);
                d.build()
            };

            // 1. CurrentProficiencySkillDefinition through EngineQuery::ResourcePool:
            //    (a) unregistered -> LayerAbsent (NOT NotPorted);
            //    (b) ordinary-only handler -> NotPorted ("no read-only implementation");
            //    (c) registered with read-only handler -> resolves pool cleanly with 0 writes / 0 loads.
            #[derive(Clone, Copy)]
            enum RegMode {
                None,
                OrdinaryOnly,
                WithReadOnly,
            }
            for mode in [RegMode::None, RegMode::OrdinaryOnly, RegMode::WithReadOnly] {
                let dir = std::env::temp_dir().join(format!(
                    "ow-pools-sol-r2-prof-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                let _ = std::fs::remove_dir_all(&dir);
                let bytes = package();
                let willow = willow_package();
                let defs = DefStore::from_synthetic(
                    &dir,
                    &[("Engine.upk", &bytes), ("WillowGame.upk", &willow)],
                    IdentityPolicy::FirstInScanOrder,
                    ParityMode::Off,
                )
                .unwrap();
                let attrs = Rc::new(AttributeSystem::standard().unwrap());
                let mut vm = Vm::new(ObjectSpace::new(), defs, attrs, ParityMode::Off);
                let obj_cls = vm.find_class("Engine.Object").unwrap();
                let actor_cls = vm.find_class("Engine.Actor").unwrap();
                let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
                let mgr_cls = vm.find_class("Engine.ResourcePoolManager").unwrap();
                let pool_cls = vm.find_class("Engine.ResourcePool").unwrap();
                let res_cls = vm.find_class("Engine.ResourceDefinition").unwrap();

                let prop = |s: &mut ObjectSpace, name: &str, kind: PropKind| {
                    PropertyDecl::new(s.names.intern(name), kind)
                };
                let obj_kind = PropKind::Object { class: obj_cls };
                let wi_props = vec![prop(&mut vm.space, "Game", obj_kind.clone())];
                let wi_cls = vm
                    .space
                    .classes
                    .define("Test.ProfWorldInfo", Some(actor_cls), wi_props)
                    .unwrap();
                let wg_props = vec![
                    prop(&mut vm.space, "GlobalSkillManager", obj_kind.clone()),
                    prop(&mut vm.space, "Role", PropKind::Byte { enum_: None }),
                ];
                let wg_cls = vm
                    .space
                    .classes
                    .define("WillowGame.WillowGameInfo", Some(actor_cls), wg_props)
                    .unwrap();
                let smgr_props = vec![prop(
                    &mut vm.space,
                    "ActiveSkills",
                    PropKind::Array(Box::new(obj_kind.clone())),
                )];
                let skill_mgr_cls = vm
                    .space
                    .classes
                    .define("WillowGame.SkillEffectManager", Some(obj_cls), smgr_props)
                    .unwrap();
                let skill_props = vec![
                    prop(&mut vm.space, "Definition", obj_kind.clone()),
                    prop(&mut vm.space, "SkillInstigator", obj_kind.clone()),
                ];
                // Inherit Engine.Controller (an IResourcePoolProvider) so EngineQuery::ResourcePool resolves through
                // CurrentProficiencySkillAttributeContextResolver -> Skill -> ResourcePoolManager -> Some(pool).
                let skill_cls = vm
                    .space
                    .classes
                    .define("WillowGame.Skill", Some(ctrl_cls), skill_props)
                    .unwrap();
                let skill_def_cls = vm
                    .space
                    .classes
                    .define("WillowGame.SkillDefinition", Some(obj_cls), Vec::new())
                    .unwrap();
                let tree_cls = vm
                    .space
                    .classes
                    .define("WillowGame.PlayerSkillTree", Some(obj_cls), Vec::new())
                    .unwrap();
                let wpc_props = vec![
                    prop(&mut vm.space, "WorldInfo", PropKind::Object { class: wi_cls }),
                    prop(&mut vm.space, "PlayerSkillTree", PropKind::Object { class: tree_cls }),
                ];
                let wpc_cls = vm
                    .space
                    .classes
                    .define("WillowGame.WillowPlayerController", Some(ctrl_cls), wpc_props)
                    .unwrap();
                let prof_res_cls = vm
                    .space
                    .classes
                    .define(
                        "WillowGame.CurrentProficiencySkillAttributeContextResolver",
                        Some(obj_cls),
                        Vec::new(),
                    )
                    .unwrap();

                let query = crate::query::install(&mut vm).unwrap();
                let _actors = vm.add_service(Actors::new(actor_cls)).unwrap();
                super::Pack.register(&mut vm).unwrap();

                let wi = vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
                let wg = vm.space.alloc(wg_cls, "WG", None, Origin::Runtime).unwrap();
                let smgr = vm.space.alloc(skill_mgr_cls, "SMgr", None, Origin::Runtime).unwrap();
                let tree = vm.space.alloc(tree_cls, "Tree", None, Origin::Runtime).unwrap();
                let wpc = vm.space.alloc(wpc_cls, "Wpc", None, Origin::Runtime).unwrap();
                let pdef = vm.space.alloc(skill_def_cls, "Prof_SMG", None, Origin::Runtime).unwrap();
                let skill = vm.space.alloc(skill_cls, "ActiveProfSkill", None, Origin::Runtime).unwrap();
                let mgr = vm.space.alloc(mgr_cls, "PoolMgr", None, Origin::Runtime).unwrap();
                let pool = vm.space.alloc(pool_cls, "ProfPool", None, Origin::Runtime).unwrap();
                let res = vm.space.alloc(res_cls, "ProfResDef", None, Origin::Runtime).unwrap();
                let prof_res = vm.space.alloc(prof_res_cls, "ProfRes", None, Origin::Runtime).unwrap();

                set_field(&mut vm.space, wi, "Game", Value::Object(Some(wg))).unwrap();
                set_field(&mut vm.space, wg, "GlobalSkillManager", Value::Object(Some(smgr))).unwrap();
                set_field(&mut vm.space, wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
                set_field(&mut vm.space, wpc, "PlayerSkillTree", Value::Object(Some(tree))).unwrap();
                set_field(&mut vm.space, skill, "Definition", Value::Object(Some(pdef))).unwrap();
                set_field(&mut vm.space, skill, "SkillInstigator", Value::Object(Some(wpc))).unwrap();
                set_field(&mut vm.space, skill, "ResourcePoolManager", Value::Object(Some(mgr))).unwrap();
                set_field(&mut vm.space, smgr, "ActiveSkills", Value::array(vec![Value::Object(Some(skill))])).unwrap();
                set_field(&mut vm.space, res, "ResourceContextResolver", Value::Object(Some(prof_res))).unwrap();
                set_slot(&mut vm.space, mgr, 0, Some(pool)).unwrap();
                vm.service::<PoolMaps>().unwrap().borrow_mut().set(mgr, res, 0);

                match mode {
                    RegMode::None => {}
                    RegMode::OrdinaryOnly => {
                        let ord: crate::query::QueryFn =
                            Rc::new(move |_, s, _| Ok((s == tree).then_some(pdef)));
                        query
                            .borrow_mut()
                            .register(QueryKind::CurrentProficiencySkillDefinition, ord)
                            .unwrap();
                    }
                    RegMode::WithReadOnly => {
                        let ord: crate::query::QueryFn =
                            Rc::new(move |_, s, _| Ok((s == tree).then_some(pdef)));
                        let ro: crate::query::ReadOnlyQueryFn =
                            Rc::new(move |_, s, _, _| Ok((s == tree).then_some(pdef)));
                        query
                            .borrow_mut()
                            .register_with_read_only(QueryKind::CurrentProficiencySkillDefinition, ord, ro)
                            .unwrap();
                    }
                }

                let before = Counters::read(&vm);
                let out = vm.engine_query(EngineQuery::ResourcePool { resource: res }, wpc);
                match mode {
                    RegMode::None => assert!(
                        matches!(out, Err(AttrError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))),
                        "unregistered CurrentProficiencySkillDefinition must return LayerAbsent, got {out:?}"
                    ),
                    RegMode::OrdinaryOnly => assert!(
                        matches!(out, Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotPorted && n.what.contains("no read-only implementation")),
                        "unpaired CurrentProficiencySkillDefinition must return NotPorted, got {out:?}"
                    ),
                    RegMode::WithReadOnly => assert_eq!(
                        out.unwrap(),
                        Some(pool),
                        "read-only CurrentProficiencySkillDefinition must resolve pool"
                    ),
                }
                assert_eq!(Counters::read(&vm), before, "0 writes / 0 loads");
                let _ = std::fs::remove_dir_all(&dir);
            }

            // 2. StatusEffectsComponent through EngineQuery::ResourcePool:
            for mode in [RegMode::None, RegMode::OrdinaryOnly, RegMode::WithReadOnly] {
                let dir = std::env::temp_dir().join(format!(
                    "ow-pools-sol-r2-status-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                let _ = std::fs::remove_dir_all(&dir);
                let bytes = package();
                let willow = status_willow_pkg();
                let defs = DefStore::from_synthetic(
                    &dir,
                    &[("Engine.upk", &bytes), ("WillowGame.upk", &willow)],
                    IdentityPolicy::FirstInScanOrder,
                    ParityMode::Off,
                )
                .unwrap();
                let attrs = Rc::new(AttributeSystem::standard().unwrap());
                let mut vm = Vm::new(ObjectSpace::new(), defs, attrs, ParityMode::Off);
                let obj_cls = vm.find_class("Engine.Object").unwrap();
                let actor_cls = vm.find_class("Engine.Actor").unwrap();
                let ctrl_cls = vm.find_class("Engine.Controller").unwrap();
                let mgr_cls = vm.find_class("Engine.ResourcePoolManager").unwrap();
                let pool_cls = vm.find_class("Engine.ResourcePool").unwrap();
                let res_cls = vm.find_class("Engine.ResourceDefinition").unwrap();

                let iface_cls = vm.find_class("WillowGame.IStatusEffectTarget").unwrap();
                let _comp_cls = vm.find_class("WillowGame.StatusEffectsComponent").unwrap();
                let target_cls = vm.find_class("WillowGame.StatusTargetActor").unwrap();
                {
                    let (code, store) = vm.defs.code_mut();
                    for cid in [target_cls, iface_cls] {
                        if let Some(k) = code.key_of(cid) {
                            code.resolve_interfaces(store, k);
                        }
                    }
                }
                let status_res_cls = vm
                    .space
                    .classes
                    .define("WillowGame.StatusEffectChanceModifierResolver", Some(obj_cls), Vec::new())
                    .unwrap();

                let query = crate::query::install(&mut vm).unwrap();
                let _actors = vm.add_service(Actors::new(actor_cls)).unwrap();
                super::Pack.register(&mut vm).unwrap();

                let target = vm.space.alloc(target_cls, "Target", None, Origin::Runtime).unwrap();
                // Return a Controller (an IResourcePoolProvider) from the synthetic StatusEffectsComponent handler
                // so EngineQuery::ResourcePool resolves all the way to Some(pool).
                let comp = vm.space.alloc(ctrl_cls, "CompProvider", None, Origin::Runtime).unwrap();
                let mgr = vm.space.alloc(mgr_cls, "PoolMgr", None, Origin::Runtime).unwrap();
                let pool = vm.space.alloc(pool_cls, "StatusPool", None, Origin::Runtime).unwrap();
                let res = vm.space.alloc(res_cls, "StatusResDef", None, Origin::Runtime).unwrap();
                let status_res = vm.space.alloc(status_res_cls, "StatusRes", None, Origin::Runtime).unwrap();

                set_field(&mut vm.space, comp, "ResourcePoolManager", Value::Object(Some(mgr))).unwrap();
                set_field(&mut vm.space, res, "ResourceContextResolver", Value::Object(Some(status_res))).unwrap();
                set_slot(&mut vm.space, mgr, 0, Some(pool)).unwrap();
                vm.service::<PoolMaps>().unwrap().borrow_mut().set(mgr, res, 0);

                match mode {
                    RegMode::None => {}
                    RegMode::OrdinaryOnly => {
                        let ord: crate::query::QueryFn =
                            Rc::new(move |_, s, _| Ok((s == target).then_some(comp)));
                        query
                            .borrow_mut()
                            .register(QueryKind::StatusEffectsComponent, ord)
                            .unwrap();
                    }
                    RegMode::WithReadOnly => {
                        let ord: crate::query::QueryFn =
                            Rc::new(move |_, s, _| Ok((s == target).then_some(comp)));
                        let ro: crate::query::ReadOnlyQueryFn =
                            Rc::new(move |_, s, _, _| Ok((s == target).then_some(comp)));
                        query
                            .borrow_mut()
                            .register_with_read_only(QueryKind::StatusEffectsComponent, ord, ro)
                            .unwrap();
                    }
                }

                let before = Counters::read(&vm);
                let out = vm.engine_query(EngineQuery::ResourcePool { resource: res }, target);
                match mode {
                    RegMode::None => assert!(
                        matches!(out, Err(AttrError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))),
                        "unregistered StatusEffectsComponent must return LayerAbsent, got {out:?}"
                    ),
                    RegMode::OrdinaryOnly => assert!(
                        matches!(out, Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotPorted && n.what.contains("no read-only implementation")),
                        "unpaired StatusEffectsComponent must return NotPorted, got {out:?}"
                    ),
                    RegMode::WithReadOnly => assert_eq!(
                        out.unwrap(),
                        Some(pool),
                        "read-only StatusEffectsComponent must resolve pool"
                    ),
                }
                assert_eq!(Counters::read(&vm), before, "0 writes / 0 loads");
                let _ = std::fs::remove_dir_all(&dir);
            }
        });
    }
}
