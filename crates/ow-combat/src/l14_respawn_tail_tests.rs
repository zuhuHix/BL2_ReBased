//! Synthetic unit tests for `crate::l14_respawn_tail` (`NATIVE_L14_BLEED_OUT_RESPAWN.md` §6).
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (`AGENTS.md` rule 9).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, EnumId, FuncId, ObjRef, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::PackageStore;
use ow_package::testkit::reflect::{ClassBodySpec, class_body, toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, ints};
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;
use ow_world::world::online::EngineObject;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

use super::*;
use crate::bleed_natives::{SET_HIDDEN_HEADLESS_LINE, enable_headless_presentation};
use crate::hit::CombatState;
use crate::hit::access::{get, set};

struct Fx {
    vm: Vm,
    dir: Option<PathBuf>,
    object: ClassId,
    package_cls: ClassId,
    actor: ClassId,
    world_info: ClassId,
    level_streaming_persistent: ClassId,
    controller: ClassId,
    vehicle: ClassId,
    player_pawn: ClassId,
    wpc: ClassId,
    player_class_def: ClassId,
    injured_def: ClassId,
    nav_point: ClassId,
    hud: ClassId,
    skill: ClassId,
    globals: ClassId,
    prim_comp: ClassId,
    skel_comp: ClassId,
    psc: ClassId,
    emitter: ClassId,
    emitter_pool: ClassId,
    material: ClassId,
    mat_inst_const: ClassId,
    mat_other: ClassId,
    engine_cls: ClassId,
    effect_coord: ClassId,
    effect_def: ClassId,
    plain_target: ClassId,
    vector_sid: StructId,
    color_sid: StructId,
    nbop_sid: StructId,
    ak_info_sid: StructId,
    proc_sid: StructId,
    f_get_skill_state: FuncId,
    f_is_for_instigator: FuncId,
    f_ne_iface: FuncId,
    f_get_injured_def: FuncId,
    f_get_hud_movie: FuncId,
    f_start_fade: FuncId,
    f_set_anchor: FuncId,
    f_get_vlm: FuncId,
    f_notify_cinematic: FuncId,
    f_get_map_name: FuncId,
    f_is_split_screen: FuncId,
    f_get_bone_loc: FuncId,
    f_set_rb_collides: FuncId,
    f_get_material: FuncId,
    f_deactivate_sys: FuncId,
    f_emitter_set_tpl: FuncId,
    f_spawn_emitter: FuncId,
    f_play_world_ak: FuncId,
    f_push_effect: FuncId,
    f_pop_effect: FuncId,
}

impl Drop for Fx {
    fn drop(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn empty_vm(parity: ParityMode) -> Vm {
    let defs = DefStore::new(PackageStore::new(std::path::PathBuf::new()), IdentityPolicy::FirstInScanOrder, parity);
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), parity);
    vm.add_service(CombatState::default()).unwrap();
    vm
}

fn def_enum(vm: &mut Vm, path: &str, values: &[&str]) -> EnumId {
    let ids = values.iter().map(|v| vm.space.names.intern(v)).collect();
    vm.space.classes.define_enum(path, ids).unwrap()
}

fn def_struct(vm: &mut Vm, path: &str, fields: &[(&str, PropKind, i32)]) -> StructId {
    let decls = fields
        .iter()
        .map(|(name, kind, dim)| PropertyDecl::new(vm.space.names.intern(name), kind.clone()).with_array_dim(*dim))
        .collect();
    vm.space.classes.define_struct(path, None, decls).unwrap()
}

fn def_class(vm: &mut Vm, path: &str, sup: Option<ClassId>, props: &[(&str, PropKind, i32)]) -> ClassId {
    let decls = props
        .iter()
        .map(|(name, kind, dim)| PropertyDecl::new(vm.space.names.intern(name), kind.clone()).with_array_dim(*dim))
        .collect();
    vm.space.classes.define(path, sup, decls).unwrap()
}

fn def_native(
    vm: &mut Vm,
    path: &str,
    owner: ClassId,
    params: &[(&str, PropKind, bool)],
    ret: Option<PropKind>,
) -> FuncId {
    const CPF_OPTIONAL_PARM: u64 = 0x10;
    let params = params
        .iter()
        .map(|(name, kind, optional)| {
            let mut d = PropertyDecl::new(vm.space.names.intern(name), kind.clone());
            if *optional {
                d = d.with_flags(CPF_OPTIONAL_PARM);
            }
            d
        })
        .collect();
    let d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
        .with_owner(owner)
        .with_params(params);
    let d = match ret {
        Some(k) => d.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), k)),
        None => d,
    };
    vm.declare_function(d).unwrap()
}

fn make(vm: &mut Vm, cls: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(cls, name, None, Origin::Runtime).unwrap()
}

fn make_with_outer(vm: &mut Vm, cls: ClassId, name: &str, outer: ObjRef) -> ObjRef {
    vm.space.alloc(cls, name, Some(outer), Origin::Runtime).unwrap()
}

fn vec_val(sid: StructId, x: f32, y: f32, z: f32) -> Value {
    Value::structure(sid, vec![Value::Float(x), Value::Float(y), Value::Float(z)])
}

fn color_val(sid: StructId, r: u8, g: u8, b: u8, a: u8) -> Value {
    Value::structure(
        sid,
        vec![Value::Byte(r), Value::Byte(g), Value::Byte(b), Value::Byte(a)],
    )
}

fn counters(vm: &Vm) -> (u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
    )
}

fn real_decoded_class(t: &mut ScriptToy, name: &str, super_ref: i32, within: i32, flags: u32, table: &[i32]) -> i32 {
    let at = t.p.next_export();
    let spec = ClassBodySpec {
        flags,
        interfaces: table.iter().map(|&c| (c, 0)).collect(),
        ..ClassBodySpec::new(super_ref, within, at + 1)
    };
    let body = class_body(&mut t.p, &spec);
    let mut export = Export::new(0, name, body);
    export.super_ = super_ref;
    assert_eq!(t.p.add_export_with(export), at);
    let mut default = ints(&[0]);
    default.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(at, &format!("Default__{name}"), default));
    at
}

fn synthetic_vm(parity: ParityMode) -> (Vm, PathBuf) {
    const INTERFACE: u32 = 2 | 0x4000;
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l14-respawn-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "FloatProperty", "IntProperty"]);
        let obj = real_decoded_class(&mut t, "Object", 0, 1, 2, &[]);
        let vec_s = toy_struct(&mut t, obj, "Vector", None);
        t.prop("Float", vec_s, "X", 0, 0);
        t.prop("Float", vec_s, "Y", 0, 0);
        t.prop("Float", vec_s, "Z", 0, 0);
        let rot_s = toy_struct(&mut t, obj, "Rotator", None);
        t.prop("Int", rot_s, "Pitch", 0, 0);
        t.prop("Int", rot_s, "Yaw", 0, 0);
        t.prop("Int", rot_s, "Roll", 0, 0);
        t.build()
    };
    let engine = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ObjectProperty",
            "BoolProperty",
            "FloatProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let vec_s = t.p.add_import("Core", "ScriptStruct", obj, "Vector");
        let rot_s = t.p.add_import("Core", "ScriptStruct", obj, "Rotator");
        let actor = real_decoded_class(&mut t, "Actor", obj, obj, 2, &[]);
        t.prop("Object", actor, "WorldInfo", 0, obj);
        t.prop("Object", actor, "Owner", 0, obj);
        t.prop("Object", actor, "Instigator", 0, obj);
        t.prop("Object", actor, "Base", 0, obj);
        t.prop("Float", actor, "CreationTime", 0, 0);
        t.prop("Struct", actor, "Location", 0, vec_s);
        t.prop("Struct", actor, "Rotation", 0, rot_s);
        for flag in [
            "bStatic",
            "bNoDelete",
            "bDeleteMe",
            "bHidden",
            "bNetDirty",
            "bCollideWorld",
            "bCollideWhenPlacing",
            "bCollideActors",
            "bShouldBaseAtStartup",
        ] {
            t.prop("Bool", actor, flag, 0, 0);
        }
        toy_array_of(&mut t, actor, "Components", "Object", obj);
        toy_array_of(&mut t, actor, "AllComponents", "Object", obj);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "BoolProperty", "ArrayProperty"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let _iproxy = real_decoded_class(&mut t, "ICoordinatedEffectTargetProxy", obj, obj, INTERFACE, &[]);
        let _plain = real_decoded_class(&mut t, "PlainTarget", actor, obj, 2, &[]);
        let vlm = real_decoded_class(&mut t, "VehicleLifetimeManager", actor, obj, 2, &[]);
        t.prop("Bool", vlm, "Initialized", 0, 0);
        toy_array_of(&mut t, vlm, "AllVehicles", "Object", obj);
        t.build()
    };
    let files = [
        ("Core.upk", core.as_slice()),
        ("Engine.upk", engine.as_slice()),
        ("WillowGame.upk", willow.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, parity).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), parity);
    vm.add_service(CombatState::default()).unwrap();
    (vm, dir)
}

fn fx(parity: ParityMode) -> Fx {
    let (mut vm, dir) = synthetic_vm(parity);
    let object = vm.find_class("Core.Object").unwrap();
    let actor = vm.find_class("Engine.Actor").unwrap();
    let _iproxy = vm.find_class(COORDINATOR_TARGET_PROXY_INTERFACE).unwrap();
    let plain_target = vm.find_class("WillowGame.PlainTarget").unwrap();
    let vlm = vm.find_class("WillowGame.VehicleLifetimeManager").unwrap();
    let package_cls = def_class(&mut vm, "Core.Package", Some(object), &[]);
    let obj_k = PropKind::Object { class: object };
    let iface_k = PropKind::Interface { class: object };

    let vector_sid = vm.space.classes.struct_by_path("Core.Object.Vector").unwrap();
    let rotator_sid = vm.space.classes.struct_by_path("Core.Object.Rotator").unwrap();

    let e_net_mode = def_enum(
        &mut vm,
        "Engine.WorldInfo.ENetMode",
        &["NM_Standalone", "NM_DedicatedServer", "NM_ListenServer", "NM_Client"],
    );
    let e_rb_chan = def_enum(
        &mut vm,
        "Engine.PrimitiveComponent.ERBCollisionChannel",
        &[
            "RBCC_Default",
            "RBCC_Nothing",
            "RBCC_Pawn",
            "RBCC_Vehicle",
            "RBCC_Water",
            "RBCC_MAX",
        ],
    );

    let color_sid = def_struct(
        &mut vm,
        "Core.Object.Color",
        &[
            ("R", PropKind::Byte { enum_: None }, 1),
            ("G", PropKind::Byte { enum_: None }, 1),
            ("B", PropKind::Byte { enum_: None }, 1),
            ("A", PropKind::Byte { enum_: None }, 1),
        ],
    );
    let nbop_sid = def_struct(
        &mut vm,
        "Core.Object.NameBasedObjectPath",
        &[
            ("PathComponentNames", PropKind::Array(Box::new(PropKind::Name)), 1),
            ("IsSubobjectMask", PropKind::Byte { enum_: None }, 1),
        ],
    );
    let rb_chan_sid = def_struct(
        &mut vm,
        "Engine.PrimitiveComponent.RBCollisionChannelContainer",
        &[
            ("Default", PropKind::Bool, 1),
            ("Nothing", PropKind::Bool, 1),
            ("Pawn", PropKind::Bool, 1),
            ("Vehicle", PropKind::Bool, 1),
            ("Water", PropKind::Bool, 1),
        ],
    );
    let ak_info_sid = def_struct(
        &mut vm,
        "Engine.AkEvent.AkPlayingInfo",
        &[
            ("AkPlayingId", PropKind::Int, 1),
            ("SourceComponent", obj_k.clone(), 1),
        ],
    );
    let proc_sid = def_struct(
        &mut vm,
        "WillowGame.WillowEffectCoordinator.CoordinatedEffectProcess",
        &[("Target", obj_k.clone(), 1)],
    );

    let world_info = def_class(
        &mut vm,
        "Engine.WorldInfo",
        Some(actor),
        &[
            ("TimeSeconds", PropKind::Float, 1),
            ("NetMode", PropKind::Byte { enum_: Some(e_net_mode) }, 1),
            ("CommittedPersistentLevel", obj_k.clone(), 1),
            ("StreamingLevels", PropKind::Array(Box::new(obj_k.clone())), 1),
        ],
    );
    let level_streaming = def_class(
        &mut vm,
        "Engine.LevelStreaming",
        Some(object),
        &[("LoadedLevel", obj_k.clone(), 1)],
    );
    let level_streaming_persistent = def_class(
        &mut vm,
        "Engine.LevelStreamingPersistent",
        Some(level_streaming),
        &[],
    );
    let controller = def_class(
        &mut vm,
        "Engine.Controller",
        Some(actor),
        &[
            ("Pawn", obj_k.clone(), 1),
            ("bIsHumanPlayer", PropKind::Bool, 1),
        ],
    );
    let pawn = def_class(
        &mut vm,
        "Engine.Pawn",
        Some(actor),
        &[
            ("Anchor", obj_k.clone(), 1),
            ("LastAnchor", obj_k.clone(), 1),
            ("LastValidAnchorTime", PropKind::Float, 1),
            ("Controller", obj_k.clone(), 1),
            ("DrivenVehicle", obj_k.clone(), 1),
        ],
    );
    let vehicle = def_class(
        &mut vm,
        "Engine.Vehicle",
        Some(pawn),
        &[("Driver", obj_k.clone(), 1)],
    );
    let willow_pawn = def_class(&mut vm, "WillowGame.WillowPawn", Some(pawn), &[]);
    let player_pawn = def_class(
        &mut vm,
        "WillowGame.WillowPlayerPawn",
        Some(willow_pawn),
        &[("UseInjuredDefinitionOverride", PropKind::Int, 1)],
    );
    let wpc = def_class(
        &mut vm,
        "WillowGame.WillowPlayerController",
        Some(controller),
        &[("PlayerClass", obj_k.clone(), 1)],
    );
    let char_class_def = def_class(
        &mut vm,
        "WillowGame.WillowCharacterClassDefinition",
        Some(object),
        &[("CharacterInjuredDefinition", obj_k.clone(), 1)],
    );
    let player_class_def = def_class(
        &mut vm,
        "WillowGame.PlayerClassDefinition",
        Some(char_class_def),
        &[
            ("CharacterInjuredDefinitionOverride", obj_k.clone(), 1),
            ("InjuredDefOverridePath", PropKind::Struct(nbop_sid), 1),
        ],
    );
    let injured_def = def_class(&mut vm, "WillowGame.InjuredDefinition", Some(object), &[]);
    let nav_point = def_class(
        &mut vm,
        "Engine.NavigationPoint",
        Some(actor),
        &[
            ("AnchoredPawn", obj_k.clone(), 1),
            ("LastAnchoredPawnTime", PropKind::Float, 1),
        ],
    );
    let hud = def_class(
        &mut vm,
        "WillowGame.WillowHUD",
        Some(actor),
        &[
            ("HUDMovie", obj_k.clone(), 1),
            ("ScreenFadeStartOpacity", PropKind::Float, 1),
            ("ScreenFadeOpacity", PropKind::Float, 1),
            ("ScreenFadeDuration", PropKind::Float, 1),
            ("ScreenFadeStartTime", PropKind::Float, 1),
            ("ScreenFadeColor", PropKind::Struct(color_sid), 1),
        ],
    );
    let skill = def_class(
        &mut vm,
        "WillowGame.Skill",
        Some(object),
        &[
            ("SkillState", PropKind::Byte { enum_: None }, 1),
            ("SkillInstigator", obj_k.clone(), 1),
        ],
    );
    let globals = def_class(
        &mut vm,
        "WillowGame.WillowGlobals",
        Some(object),
        &[("TheVehicleLifetimeManager", obj_k.clone(), 1)],
    );
    let prim_comp = def_class(
        &mut vm,
        "Engine.PrimitiveComponent",
        Some(object),
        &[
            ("RBCollideWithChannels", PropKind::Struct(rb_chan_sid), 1),
            ("LastRenderTime", PropKind::Float, 1),
            ("BodyInstance", obj_k.clone(), 1),
        ],
    );
    let skel_comp = def_class(
        &mut vm,
        "Engine.SkeletalMeshComponent",
        Some(prim_comp),
        &[
            ("SkeletalMesh", obj_k.clone(), 1),
            ("SpaceBases", PropKind::Array(Box::new(PropKind::Int)), 1),
            ("ParentAnimComponent", obj_k.clone(), 1),
            ("PhysicsAssetInstance", obj_k.clone(), 1),
        ],
    );
    let tg_enum = def_enum(
        &mut vm,
        "Core.Object.ETickingGroup",
        &[
            "TG_PreAsyncWork",
            "TG_DuringAsyncWork",
            "TG_PostAsyncWork",
            "TG_PostUpdateWork",
            "TG_EffectsUpdateWork",
        ],
    );
    let psc = def_class(
        &mut vm,
        "Engine.ParticleSystemComponent",
        Some(prim_comp),
        &[
            ("bSuppressSpawning", PropKind::Bool, 1),
            ("bWasDeactivated", PropKind::Bool, 1),
            ("bCheckForKillWhileIdle", PropKind::Bool, 1),
            ("EmitterInstances", PropKind::Array(Box::new(PropKind::Int)), 1),
            ("Template", obj_k.clone(), 1),
            ("TickGroup", PropKind::Byte { enum_: Some(tg_enum) }, 1),
        ],
    );
    let emitter = def_class(
        &mut vm,
        "Engine.Emitter",
        Some(actor),
        &[
            ("ParticleSystemComponent", obj_k.clone(), 1),
            ("bPostUpdateTickGroup", PropKind::Bool, 1),
            ("bDestroyOnSystemFinish", PropKind::Bool, 1),
        ],
    );
    let emitter_pool = def_class(&mut vm, "Engine.EmitterPool", Some(actor), &[]);
    let world_sound_mgr = def_class(&mut vm, "Engine.WorldSoundManager", Some(actor), &[]);
    let mat_iface = def_class(&mut vm, "Engine.MaterialInterface", Some(object), &[]);
    let material = def_class(&mut vm, "Engine.Material", Some(mat_iface), &[]);
    let mat_inst = def_class(
        &mut vm,
        "Engine.MaterialInstance",
        Some(mat_iface),
        &[
            ("Parent", obj_k.clone(), 1),
            ("ReentrantFlag", PropKind::Bool, 1),
        ],
    );
    let mat_inst_const = def_class(
        &mut vm,
        "Engine.MaterialInstanceConstant",
        Some(mat_inst),
        &[],
    );
    let mat_other = def_class(&mut vm, "Engine.UnreadMaterialSub", Some(mat_iface), &[]);
    let engine_cls = def_class(
        &mut vm,
        "Engine.Engine",
        Some(object),
        &[("DefaultMaterial", obj_k.clone(), 1)],
    );
    let effect_coord = def_class(
        &mut vm,
        "WillowGame.WillowEffectCoordinator",
        Some(object),
        &[
            ("Processes", PropKind::Array(Box::new(PropKind::Struct(proc_sid))), 1),
            ("SupportedEffects", PropKind::Array(Box::new(obj_k.clone())), 1),
        ],
    );
    let effect_def = def_class(
        &mut vm,
        "WillowGame.CoordinatedEffectDefinition",
        Some(object),
        &[("EffectDuration", PropKind::Float, 1)],
    );

    let f_get_skill_state = def_native(
        &mut vm,
        SKILL_GET_SKILL_STATE,
        skill,
        &[],
        Some(PropKind::Byte { enum_: None }),
    );
    let f_is_for_instigator = def_native(
        &mut vm,
        SKILL_IS_FOR_INSTIGATOR,
        skill,
        &[("Instigator", obj_k.clone(), false)],
        Some(PropKind::Bool),
    );
    let f_ne_iface = def_native(
        &mut vm,
        NOT_EQUAL_INTERFACE_INTERFACE,
        object,
        &[("A", iface_k.clone(), false), ("B", iface_k, false)],
        Some(PropKind::Bool),
    );
    let f_get_injured_def = def_native(
        &mut vm,
        GET_INJURED_DEFINITION,
        wpc,
        &[],
        Some(obj_k.clone()),
    );
    let f_get_hud_movie = def_native(&mut vm, HUD_GET_HUD_MOVIE, hud, &[], Some(obj_k.clone()));
    let f_start_fade = def_native(
        &mut vm,
        HUD_START_FADE,
        hud,
        &[
            ("InOpacity", PropKind::Float, false),
            ("InFadeDuration", PropKind::Float, false),
            ("InColor", PropKind::Struct(color_sid), true),
        ],
        None,
    );
    let f_set_anchor = def_native(
        &mut vm,
        PAWN_SET_ANCHOR,
        pawn,
        &[("NewAnchor", obj_k.clone(), false)],
        None,
    );
    let f_get_vlm = def_native(
        &mut vm,
        GET_VEHICLE_LIFETIME_MANAGER,
        globals,
        &[],
        Some(obj_k.clone()),
    );
    let f_notify_cinematic = def_native(
        &mut vm,
        NOTIFY_SET_CINEMATIC_MODE,
        vlm,
        &[("bInCinematicMode", PropKind::Bool, false)],
        None,
    );
    let f_get_map_name = def_native(
        &mut vm,
        GET_STREAMING_PERSISTENT_MAP_NAME,
        world_info,
        &[],
        Some(PropKind::Name),
    );
    let f_is_split_screen = def_native(
        &mut vm,
        WILLOW_PAWN_IS_SPLIT_SCREEN,
        willow_pawn,
        &[],
        Some(PropKind::Bool),
    );
    let f_get_bone_loc = def_native(
        &mut vm,
        GET_BONE_LOCATION,
        skel_comp,
        &[
            ("BoneName", PropKind::Name, false),
            ("Space", PropKind::Int, true),
        ],
        Some(PropKind::Struct(vector_sid)),
    );
    let f_set_rb_collides = def_native(
        &mut vm,
        SET_RB_COLLIDES_WITH_CHANNEL,
        prim_comp,
        &[
            ("Channel", PropKind::Byte { enum_: Some(e_rb_chan) }, false),
            ("bNewCollides", PropKind::Bool, false),
        ],
        None,
    );
    let f_get_material = def_native(
        &mut vm,
        MATERIAL_INTERFACE_GET_MATERIAL,
        mat_iface,
        &[],
        Some(obj_k.clone()),
    );
    let f_deactivate_sys = def_native(&mut vm, PSC_DEACTIVATE_SYSTEM, psc, &[], None);
    let f_emitter_set_tpl = def_native(
        &mut vm,
        EMITTER_SET_TEMPLATE,
        emitter,
        &[
            ("NewTemplate", obj_k.clone(), false),
            ("bDestroyOnFinish", PropKind::Bool, true),
        ],
        None,
    );
    let f_spawn_emitter = def_native(
        &mut vm,
        EMITTER_POOL_SPAWN_EMITTER,
        emitter_pool,
        &[
            ("EmitterTemplate", obj_k.clone(), false),
            ("SpawnLocation", PropKind::Struct(vector_sid), false),
            ("SpawnRotation", PropKind::Struct(rotator_sid), true),
            ("AttachToActor", obj_k.clone(), true),
            ("InInstigator", obj_k.clone(), true),
            ("MaxDLEPooledReuses", PropKind::Int, true),
            ("bInheritScaleFromBase", PropKind::Bool, true),
            ("bCanBeReclaimed", PropKind::Bool, true),
        ],
        Some(obj_k.clone()),
    );
    let f_play_world_ak = def_native(
        &mut vm,
        STATIC_PLAY_WORLD_AK_EVENT,
        world_sound_mgr,
        &[
            ("InSoundCue", obj_k.clone(), false),
            ("SoundLocation", PropKind::Struct(vector_sid), false),
            ("bNotReplicated", PropKind::Bool, true),
            ("bNoRepToOwner", PropKind::Bool, true),
            ("bNoRepToRelevant", PropKind::Bool, true),
            ("InSwitch", obj_k.clone(), true),
        ],
        Some(PropKind::Struct(ak_info_sid)),
    );
    let f_push_effect = def_native(
        &mut vm,
        EFFECT_COORDINATOR_PUSH,
        effect_coord,
        &[
            ("Target", obj_k.clone(), false),
            ("TheDefinition", obj_k.clone(), false),
            ("EffectOwner", obj_k.clone(), false),
            ("StartingPercent", PropKind::Float, true),
            ("IgnoreInstanceData", PropKind::Name, true),
            ("bViaReplication", PropKind::Bool, true),
            ("EffectCompleteDelegate", PropKind::Delegate, true),
        ],
        Some(PropKind::Float),
    );
    let f_pop_effect = def_native(
        &mut vm,
        EFFECT_COORDINATOR_POP,
        effect_coord,
        &[
            ("Target", obj_k.clone(), false),
            ("TheDefinition", obj_k.clone(), false),
            ("EffectOwner", obj_k, false),
            ("IncludeChainedEffects", PropKind::Bool, true),
        ],
        Some(PropKind::Bool),
    );

    register(&mut vm).unwrap();

    Fx {
        vm,
        dir: Some(dir),
        object,
        package_cls,
        actor,
        world_info,
        level_streaming_persistent,
        controller,
        vehicle,
        player_pawn,
        wpc,
        player_class_def,
        injured_def,
        nav_point,
        hud,
        skill,
        globals,
        prim_comp,
        skel_comp,
        psc,
        emitter,
        emitter_pool,
        material,
        mat_inst_const,
        mat_other,
        engine_cls,
        effect_coord,
        effect_def,
        plain_target,
        vector_sid,
        color_sid,
        nbop_sid,
        ak_info_sid,
        proc_sid,
        f_get_skill_state,
        f_is_for_instigator,
        f_ne_iface,
        f_get_injured_def,
        f_get_hud_movie,
        f_start_fade,
        f_set_anchor,
        f_get_vlm,
        f_notify_cinematic,
        f_get_map_name,
        f_is_split_screen,
        f_get_bone_loc,
        f_set_rb_collides,
        f_get_material,
        f_deactivate_sys,
        f_emitter_set_tpl,
        f_spawn_emitter,
        f_play_world_ak,
        f_push_effect,
        f_pop_effect,
    }
}

/// §6.1: Skill.GetSkillState & Skill.IsSkillForInstigator (+ unloaded receiver -> NotRead, zero writes).
#[test]
fn skill_state_and_instigator() {
    let mut x = fx(ParityMode::Off);
    let s = make(&mut x.vm, x.skill, "Skill_0");
    let c1 = make(&mut x.vm, x.controller, "Ctrl_1");
    let c2 = make(&mut x.vm, x.controller, "Ctrl_2");
    set(&mut x.vm, s, "SkillState", Value::Byte(2)).unwrap();

    assert_eq!(x.vm.call(x.f_get_skill_state, Some(s), vec![]).unwrap().ret, Value::Byte(2));
    // None == None -> true
    assert_eq!(
        x.vm.call(x.f_is_for_instigator, Some(s), vec![Value::Object(None)]).unwrap().ret,
        Value::Bool(true)
    );
    assert_eq!(
        x.vm.call(x.f_is_for_instigator, Some(s), vec![Value::Object(Some(c1))]).unwrap().ret,
        Value::Bool(false)
    );
    set(&mut x.vm, s, "SkillInstigator", Value::Object(Some(c1))).unwrap();
    assert_eq!(
        x.vm.call(x.f_is_for_instigator, Some(s), vec![Value::Object(Some(c1))]).unwrap().ret,
        Value::Bool(true)
    );
    assert_eq!(
        x.vm.call(x.f_is_for_instigator, Some(s), vec![Value::Object(Some(c2))]).unwrap().ret,
        Value::Bool(false)
    );

    // Unloaded receiver -> NotRead, zero writes.
    let ghost = x.vm.space.alloc_stand_in(x.skill, "ColdSkill", Origin::Resource { package: 0, index: -1 }).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_get_skill_state, Some(ghost), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        x.vm.call(x.f_is_for_instigator, Some(ghost), vec![Value::Object(None)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §6.2: Object.NotEqual_InterfaceInterface.
#[test]
fn not_equal_interface_interface_semantics() {
    let mut x = fx(ParityMode::Off);
    let a = make(&mut x.vm, x.object, "ObjA");
    let b = make(&mut x.vm, x.object, "ObjB");

    // #884 §2.3: both non-None referencing the SAME object must refuse write-free with NotPorted because
    // Value::Interface(Option<ObjRef>) does not carry interface descriptor identity.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_ne_iface, None, vec![Value::Interface(Some(a)), Value::Interface(Some(a))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(
        x.vm.call(x.f_ne_iface, None, vec![Value::Interface(None), Value::Interface(None)]).unwrap().ret,
        Value::Bool(false)
    );
    assert_eq!(
        x.vm.call(x.f_ne_iface, None, vec![Value::Interface(None), Value::None]).unwrap().ret,
        Value::Bool(false)
    );
    assert_eq!(
        x.vm.call(x.f_ne_iface, None, vec![Value::Interface(None), Value::Interface(Some(a))]).unwrap().ret,
        Value::Bool(true)
    );
    assert_eq!(
        x.vm.call(x.f_ne_iface, None, vec![Value::Interface(Some(a)), Value::Interface(Some(b))]).unwrap().ret,
        Value::Bool(true)
    );
}

/// §6.3: WillowPlayerController.GetInjuredDefinition (all override, vehicle unwrap, and NotRead paths).
#[test]
fn get_injured_definition_paths() {
    let mut x = fx(ParityMode::Off);
    let wpc = make(&mut x.vm, x.wpc, "WPC");
    let pc = make(&mut x.vm, x.player_class_def, "MayaClass");
    let base_def = make(&mut x.vm, x.injured_def, "BaseInjured");
    let over_def = make(&mut x.vm, x.injured_def, "OverrideInjured");
    let pawn = make(&mut x.vm, x.player_pawn, "Maya");
    let veh = make(&mut x.vm, x.vehicle, "Runner");

    // PlayerClass == None -> None.
    assert_eq!(
        x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap().ret,
        Value::Object(None)
    );

    set(&mut x.vm, pc, "CharacterInjuredDefinition", Value::Object(Some(base_def))).unwrap();
    set(&mut x.vm, wpc, "PlayerClass", Value::Object(Some(pc))).unwrap();
    set(&mut x.vm, wpc, "Pawn", Value::Object(Some(pawn))).unwrap();

    // UseInjuredDefinitionOverride == 0 -> base definition.
    assert_eq!(
        x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap().ret,
        Value::Object(Some(base_def))
    );

    // Override > 0 with CharacterInjuredDefinitionOverride populated -> override.
    set(&mut x.vm, pawn, "UseInjuredDefinitionOverride", Value::Int(1)).unwrap();
    set(&mut x.vm, pc, "CharacterInjuredDefinitionOverride", Value::Object(Some(over_def))).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap().ret,
        Value::Object(Some(over_def))
    );

    // Driven vehicle unwraps Vehicle.Driver before checking UseInjuredDefinitionOverride.
    set(&mut x.vm, veh, "Driver", Value::Object(Some(pawn))).unwrap();
    set(&mut x.vm, wpc, "Pawn", Value::Object(Some(veh))).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap().ret,
        Value::Object(Some(over_def))
    );

    // Override > 0, CharacterInjuredDefinitionOverride == None, empty InjuredDefOverridePath -> falls back to base.
    set(&mut x.vm, pc, "CharacterInjuredDefinitionOverride", Value::Object(None)).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap().ret,
        Value::Object(Some(base_def))
    );

    // Non-empty InjuredDefOverridePath -> NotRead with zero writes/loads.
    let seg = x.vm.space.names.intern("GD_Synthetic");
    let non_empty_path = Value::structure(
        x.nbop_sid,
        vec![Value::array(vec![Value::Name(seg)]), Value::Byte(0)],
    );
    set(&mut x.vm, pc, "InjuredDefOverridePath", non_empty_path).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_get_injured_def, Some(wpc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §6.4: WillowHUD.GetHUDMovie & WillowHUD.StartFade.
#[test]
fn hud_movie_and_start_fade() {
    let mut x = fx(ParityMode::Off);
    let hud = make(&mut x.vm, x.hud, "HUD");
    let movie = make(&mut x.vm, x.object, "Movie");
    let wi = make(&mut x.vm, x.world_info, "WI");
    set(&mut x.vm, wi, "TimeSeconds", Value::Float(42.0)).unwrap();

    assert_eq!(
        x.vm.call(x.f_get_hud_movie, Some(hud), vec![]).unwrap().ret,
        Value::Object(None)
    );
    set(&mut x.vm, hud, "HUDMovie", Value::Object(Some(movie))).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_hud_movie, Some(hud), vec![]).unwrap().ret,
        Value::Object(Some(movie))
    );

    // Missing WorldInfo -> LayerAbsent leaving all 5 fields untouched.
    set(&mut x.vm, hud, "ScreenFadeOpacity", Value::Float(0.25)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_start_fade, Some(hud), vec![Value::Float(1.0), Value::Float(0.5)]),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeOpacity").unwrap(), Some(Value::Float(0.25)));

    // With WorldInfo, omitted InColor writes zeroed Color.
    set(&mut x.vm, hud, "WorldInfo", Value::Object(Some(wi))).unwrap();
    x.vm.call(x.f_start_fade, Some(hud), vec![Value::Float(1.0), Value::Float(0.5)]).unwrap();
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeStartOpacity").unwrap(), Some(Value::Float(0.25)));
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeOpacity").unwrap(), Some(Value::Float(1.0)));
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeDuration").unwrap(), Some(Value::Float(0.5)));
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeStartTime").unwrap(), Some(Value::Float(42.0)));
    assert_eq!(
        get(&mut x.vm, hud, "ScreenFadeColor").unwrap(),
        Some(color_val(x.color_sid, 0, 0, 0, 0))
    );

    // Explicit InColor writes exact Color.
    let red = color_val(x.color_sid, 200, 10, 20, 255);
    x.vm.call(
        x.f_start_fade,
        Some(hud),
        vec![Value::Float(0.0), Value::Float(1.5), red.clone()],
    )
    .unwrap();
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeStartOpacity").unwrap(), Some(Value::Float(1.0)));
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeOpacity").unwrap(), Some(Value::Float(0.0)));
    assert_eq!(get(&mut x.vm, hud, "ScreenFadeColor").unwrap(), Some(red));
}

/// §6.5: Pawn.SetAnchor (AI pawn, human player direct + via DrivenVehicle, old anchor clear, unloaded refusal).
#[test]
fn pawn_set_anchor_rules() {
    let mut x = fx(ParityMode::Off);
    let wi = make(&mut x.vm, x.world_info, "WI");
    set(&mut x.vm, wi, "TimeSeconds", Value::Float(10.0)).unwrap();

    let ai_ctrl = make(&mut x.vm, x.controller, "AICtrl");
    let human_ctrl = make(&mut x.vm, x.controller, "HumanCtrl");
    set(&mut x.vm, human_ctrl, "bIsHumanPlayer", Value::Bool(true)).unwrap();

    let pawn = make(&mut x.vm, x.player_pawn, "Pawn");
    set(&mut x.vm, pawn, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(ai_ctrl))).unwrap();

    let nav1 = make(&mut x.vm, x.nav_point, "Nav1");
    let nav2 = make(&mut x.vm, x.nav_point, "Nav2");

    // AI pawn sets NewAnchor.AnchoredPawn = pawn.
    x.vm.call(x.f_set_anchor, Some(pawn), vec![Value::Object(Some(nav1))]).unwrap();
    assert_eq!(get(&mut x.vm, pawn, "Anchor").unwrap(), Some(Value::Object(Some(nav1))));
    assert_eq!(get(&mut x.vm, pawn, "LastAnchor").unwrap(), Some(Value::Object(Some(nav1))));
    assert_eq!(get(&mut x.vm, pawn, "LastValidAnchorTime").unwrap(), Some(Value::Float(10.0)));
    assert_eq!(get(&mut x.vm, nav1, "AnchoredPawn").unwrap(), Some(Value::Object(Some(pawn))));

    // Human player (via DrivenVehicle.Controller) clears old anchor and leaves nav2.AnchoredPawn untouched.
    let veh = make(&mut x.vm, x.vehicle, "Veh");
    set(&mut x.vm, veh, "Controller", Value::Object(Some(human_ctrl))).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(None)).unwrap();
    set(&mut x.vm, pawn, "DrivenVehicle", Value::Object(Some(veh))).unwrap();
    set(&mut x.vm, wi, "TimeSeconds", Value::Float(25.0)).unwrap();

    x.vm.call(x.f_set_anchor, Some(pawn), vec![Value::Object(Some(nav2))]).unwrap();
    assert_eq!(get(&mut x.vm, nav1, "AnchoredPawn").unwrap(), Some(Value::Object(None)));
    assert_eq!(get(&mut x.vm, nav1, "LastAnchoredPawnTime").unwrap(), Some(Value::Float(25.0)));
    assert_eq!(get(&mut x.vm, pawn, "Anchor").unwrap(), Some(Value::Object(Some(nav2))));
    assert_eq!(get(&mut x.vm, pawn, "LastAnchor").unwrap(), Some(Value::Object(Some(nav2))));
    assert_eq!(get(&mut x.vm, pawn, "LastValidAnchorTime").unwrap(), Some(Value::Float(25.0)));
    assert_eq!(get(&mut x.vm, nav2, "AnchoredPawn").unwrap(), Some(Value::Object(None)));

    // Detaching with None clears Anchor without touching LastAnchor.
    x.vm.call(x.f_set_anchor, Some(pawn), vec![Value::Object(None)]).unwrap();
    assert_eq!(get(&mut x.vm, pawn, "Anchor").unwrap(), Some(Value::Object(None)));
    assert_eq!(get(&mut x.vm, pawn, "LastAnchor").unwrap(), Some(Value::Object(Some(nav2))));

    // #884 §2.7: on the human-controlled pawn path (bIsHumanPlayer == true), NewAnchor is validated for class without
    // requiring residency (succeeds with unloaded NavigationPoint handle without loading it).
    let cold_nav = x
        .vm
        .space
        .alloc_stand_in(x.nav_point, "ColdNav", Origin::Resource { package: 0, index: -1 })
        .unwrap();
    set(&mut x.vm, wi, "TimeSeconds", Value::Float(30.0)).unwrap();
    let loads_before = x.vm.defs.load_transitions();
    x.vm.call(x.f_set_anchor, Some(pawn), vec![Value::Object(Some(cold_nav))]).unwrap();
    assert_eq!(x.vm.defs.load_transitions(), loads_before, "unloaded NewAnchor must not be loaded on human path");
    assert_eq!(get(&mut x.vm, pawn, "Anchor").unwrap(), Some(Value::Object(Some(cold_nav))));
    assert_eq!(get(&mut x.vm, pawn, "LastAnchor").unwrap(), Some(Value::Object(Some(cold_nav))));
    assert_eq!(get(&mut x.vm, pawn, "LastValidAnchorTime").unwrap(), Some(Value::Float(30.0)));

    // Non-human pawn (bIsHumanPlayer == false) with unloaded NewAnchor -> refuses write-free with NotRead (because
    // NewAnchor.AnchoredPawn would be written).
    let ai_pawn = make(&mut x.vm, x.player_pawn, "AIPawn");
    set(&mut x.vm, ai_pawn, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(&mut x.vm, ai_pawn, "Controller", Value::Object(Some(ai_ctrl))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_anchor, Some(ai_pawn), vec![Value::Object(Some(cold_nav))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §6.6: WillowGlobals.GetVehicleLifetimeManager & VehicleLifetimeManager.NotifySetCinematicMode.
#[test]
fn vehicle_lifetime_manager_spawn_and_cinematic_mode() {
    let mut x = fx(ParityMode::Off);
    let wi = make(&mut x.vm, x.world_info, "WI");
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    x.vm.add_service(actors).unwrap();
    let g = make(&mut x.vm, x.globals, "Globals");

    // NM_Client with TheVehicleLifetimeManager == None -> returns None without spawning.
    set(&mut x.vm, wi, "NetMode", Value::Byte(3)).unwrap();
    let before = counters(&x.vm);
    assert_eq!(
        x.vm.call(x.f_get_vlm, Some(g), vec![]).unwrap().ret,
        Value::Object(None)
    );
    assert_eq!(counters(&x.vm), before);

    // NM_Standalone -> spawns VehicleLifetimeManager, sets Initialized + bNetDirty, caches in globals.
    set(&mut x.vm, wi, "NetMode", Value::Byte(0)).unwrap();
    let spawned = match x.vm.call(x.f_get_vlm, Some(g), vec![]).unwrap().ret {
        Value::Object(Some(o)) => o,
        other => panic!("expected spawned VehicleLifetimeManager, got {other:?}"),
    };
    assert_eq!(get(&mut x.vm, spawned, "Initialized").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, spawned, "bNetDirty").unwrap(), Some(Value::Bool(true)));
    assert_eq!(
        get(&mut x.vm, g, "TheVehicleLifetimeManager").unwrap(),
        Some(Value::Object(Some(spawned)))
    );

    // Calling again returns existing manager without spawning.
    let before = counters(&x.vm);
    assert_eq!(
        x.vm.call(x.f_get_vlm, Some(g), vec![]).unwrap().ret,
        Value::Object(Some(spawned))
    );
    assert_eq!(counters(&x.vm), before);

    // NotifySetCinematicMode on empty AllVehicles -> clean no-op.
    let before = counters(&x.vm);
    x.vm.call(x.f_notify_cinematic, Some(spawned), vec![Value::Bool(false)]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // Vehicle with components: already matching -> no-op; needing change -> NotPorted without HeadlessPresentation,
    // commits + logs under HeadlessPresentation.
    let veh = make(&mut x.vm, x.vehicle, "Runner");
    let comp = make(&mut x.vm, x.prim_comp, "MeshComp");
    set(&mut x.vm, veh, "Components", Value::array(vec![Value::Object(Some(comp))])).unwrap();
    set(&mut x.vm, spawned, "AllVehicles", Value::array(vec![Value::Object(Some(veh))])).unwrap();

    let before = counters(&x.vm);
    x.vm.call(x.f_notify_cinematic, Some(spawned), vec![Value::Bool(false)]).unwrap();
    assert_eq!(counters(&x.vm), before);

    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_notify_cinematic, Some(spawned), vec![Value::Bool(true)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);

    enable_headless_presentation(&mut x.vm).unwrap();
    x.vm.call(x.f_notify_cinematic, Some(spawned), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get(&mut x.vm, veh, "bHidden").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, veh, "bNetDirty").unwrap(), Some(Value::Bool(true)));
    assert!(x.vm.log.iter().any(|l| l == SET_HIDDEN_HEADLESS_LINE));
}

/// §6.7: WorldInfo.GetStreamingPersistentMapName.
#[test]
fn streaming_persistent_map_name_resolution() {
    let mut x = fx(ParityMode::Off);
    let pkg = make(&mut x.vm, x.package_cls, "ToyHub_P");
    let wi_bare = make(&mut x.vm, x.world_info, "WI_Bare");
    let wi_rooted = make_with_outer(&mut x.vm, x.world_info, "WI_Rooted", pkg);

    // Bare runtime WorldInfo with no committed/streaming level -> LayerAbsent.
    assert!(matches!(
        x.vm.call(x.f_get_map_name, Some(wi_bare), vec![]),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));

    // Fallback to WorldInfo outermost package name.
    let Value::Name(nid) = x.vm.call(x.f_get_map_name, Some(wi_rooted), vec![]).unwrap().ret else {
        panic!("expected Name");
    };
    assert_eq!(x.vm.space.names.text(nid), "ToyHub_P");

    // StreamingLevels LevelStreamingPersistent with LoadedLevel == None -> NotRead.
    let lsp = make(&mut x.vm, x.level_streaming_persistent, "LSP");
    set(&mut x.vm, wi_rooted, "StreamingLevels", Value::array(vec![Value::Object(Some(lsp))])).unwrap();
    assert!(matches!(
        x.vm.call(x.f_get_map_name, Some(wi_rooted), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // StreamingLevels LevelStreamingPersistent with LoadedLevel -> outermost name of LoadedLevel.
    let pkg_stream = make(&mut x.vm, x.package_cls, "ToyStream_P");
    let stream_lvl = make_with_outer(&mut x.vm, x.object, "PersistentLevel", pkg_stream);
    set(&mut x.vm, lsp, "LoadedLevel", Value::Object(Some(stream_lvl))).unwrap();
    let Value::Name(nid) = x.vm.call(x.f_get_map_name, Some(wi_rooted), vec![]).unwrap().ret else {
        panic!("expected Name");
    };
    assert_eq!(x.vm.space.names.text(nid), "ToyStream_P");

    // CommittedPersistentLevel wins over StreamingLevels.
    let pkg_commit = make(&mut x.vm, x.package_cls, "ToyCommit_P");
    let commit_lvl = make_with_outer(&mut x.vm, x.object, "PersistentLevel", pkg_commit);
    set(&mut x.vm, wi_rooted, "CommittedPersistentLevel", Value::Object(Some(commit_lvl))).unwrap();
    let Value::Name(nid) = x.vm.call(x.f_get_map_name, Some(wi_rooted), vec![]).unwrap().ret else {
        panic!("expected Name");
    };
    assert_eq!(x.vm.space.names.text(nid), "ToyCommit_P");
}

/// §6.9: SkeletalMeshComponent.GetBoneLocation (L14-R1).
#[test]
fn skeletal_mesh_get_bone_location() {
    let mut x = fx(ParityMode::Off);
    let comp = make(&mut x.vm, x.skel_comp, "SkelComp");
    let mesh = make(&mut x.vm, x.object, "ToyMesh");
    let none_name = x.vm.space.names.intern("None");
    let hips = x.vm.space.names.intern("Hips");
    let zero = vec_val(x.vector_sid, 0.0, 0.0, 0.0);

    // SkeletalMesh == None -> (0, 0, 0), no log.
    assert_eq!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(hips)]).unwrap().ret,
        zero
    );
    assert!(x.vm.log.is_empty());

    // BoneName == None with mesh set -> (0, 0, 0), no log.
    set(&mut x.vm, comp, "SkeletalMesh", Value::Object(Some(mesh))).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(none_name)]).unwrap().ret,
        zero
    );
    assert!(x.vm.log.is_empty());

    // Non-None mesh + empty SpaceBases with HeadlessPresentation OFF -> LayerAbsent.
    assert!(matches!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(hips)]),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));

    // Under approved L14-R1 (HeadlessPresentation ON) -> (0, 0, 0) + harness input log line, even when SkeletalMesh
    // handle is unloaded (#884 §3.2: mesh residency is not required unless reading mesh data).
    enable_headless_presentation(&mut x.vm).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(hips)]).unwrap().ret,
        zero
    );
    assert!(x.vm.log.iter().any(|l| l == GET_BONE_LOCATION_HEADLESS_LINE));
    let cold_mesh = x
        .vm
        .space
        .alloc_stand_in(x.object, "ColdMesh", Origin::Resource { package: 0, index: -1 })
        .unwrap();
    set(&mut x.vm, comp, "SkeletalMesh", Value::Object(Some(cold_mesh))).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(hips)]).unwrap().ret,
        zero
    );

    // Populated own SpaceBases -> typed LayerAbsent even with HeadlessPresentation ON (#884 §3.2).
    set(&mut x.vm, comp, "SpaceBases", Value::array(vec![Value::Int(1)])).unwrap();
    assert!(matches!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(hips)]),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    set(&mut x.vm, comp, "SpaceBases", Value::array(vec![])).unwrap();

    // Populated ParentAnimComponent.SpaceBases -> typed LayerAbsent; unloaded ParentAnimComponent -> NotRead.
    let parent_comp = make(&mut x.vm, x.skel_comp, "ParentSkelComp");
    set(&mut x.vm, parent_comp, "SpaceBases", Value::array(vec![Value::Int(1)])).unwrap();
    set(&mut x.vm, comp, "ParentAnimComponent", Value::Object(Some(parent_comp))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(hips)]),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    let cold_parent = x
        .vm
        .space
        .alloc_stand_in(x.skel_comp, "ColdParent", Origin::Resource { package: 0, index: -1 })
        .unwrap();
    set(&mut x.vm, comp, "ParentAnimComponent", Value::Object(Some(cold_parent))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_get_bone_loc, Some(comp), vec![Value::Name(hips)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
}

/// §6.10: PrimitiveComponent.SetRBCollidesWithChannel.
#[test]
fn set_rb_collides_with_channel_updates_single_bit() {
    let mut x = fx(ParityMode::Off);
    let comp = make(&mut x.vm, x.prim_comp, "Prim");

    // Set channel 0 (Default) and channel 2 (Pawn).
    x.vm.call(x.f_set_rb_collides, Some(comp), vec![Value::Byte(0), Value::Bool(true)]).unwrap();
    x.vm.call(x.f_set_rb_collides, Some(comp), vec![Value::Byte(2), Value::Bool(true)]).unwrap();
    // Clear channel 0; channel 2 must stay true, others false.
    x.vm.call(x.f_set_rb_collides, Some(comp), vec![Value::Byte(0), Value::Bool(false)]).unwrap();

    let Value::Struct(st) = get(&mut x.vm, comp, "RBCollideWithChannels").unwrap().unwrap() else {
        panic!("expected struct");
    };
    assert_eq!(
        st.fields,
        vec![
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(true),
            Value::Bool(false),
            Value::Bool(false),
        ]
    );

    // Out-of-range channel (RBCC_MAX = 5 or 99) -> Script error, zero writes.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_rb_collides, Some(comp), vec![Value::Byte(5), Value::Bool(true)]),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        x.vm.call(x.f_set_rb_collides, Some(comp), vec![Value::Byte(99), Value::Bool(true)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);

    // #884 §3.3: live rigid body (`BodyInstance != None`) returns LayerAbsent("a physics layer (rigid bodies)") write-free.
    let body = make(&mut x.vm, x.object, "LiveBody");
    set(&mut x.vm, comp, "BodyInstance", Value::Object(Some(body))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_rb_collides, Some(comp), vec![Value::Byte(0), Value::Bool(true)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::LayerAbsent("a physics layer (rigid bodies)")
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §6.11: MaterialInterface.GetMaterial (self, parent chain, missing Parent, cycle without mutating ReentrantFlag).
#[test]
fn material_interface_get_material_paths() {
    let mut x = fx(ParityMode::Off);
    let mat = make(&mut x.vm, x.material, "BaseMat");
    let def_mat = make(&mut x.vm, x.material, "DefaultMat");
    let eng = make(&mut x.vm, x.engine_cls, "Engine");
    set(&mut x.vm, eng, "DefaultMaterial", Value::Object(Some(def_mat))).unwrap();
    x.vm.add_service(EngineObject(eng)).unwrap();

    let mic1 = make(&mut x.vm, x.mat_inst_const, "MIC1");
    let mic2 = make(&mut x.vm, x.mat_inst_const, "MIC2");

    // Material returns self.
    assert_eq!(
        x.vm.call(x.f_get_material, Some(mat), vec![]).unwrap().ret,
        Value::Object(Some(mat))
    );

    // Chain MIC2 -> MIC1 -> BaseMat returns BaseMat.
    set(&mut x.vm, mic1, "Parent", Value::Object(Some(mat))).unwrap();
    set(&mut x.vm, mic2, "Parent", Value::Object(Some(mic1))).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_material, Some(mic2), vec![]).unwrap().ret,
        Value::Object(Some(mat))
    );

    // Missing Parent returns Engine.DefaultMaterial.
    set(&mut x.vm, mic1, "Parent", Value::Object(None)).unwrap();
    assert_eq!(
        x.vm.call(x.f_get_material, Some(mic2), vec![]).unwrap().ret,
        Value::Object(Some(def_mat))
    );

    // Cycle MIC1 <-> MIC2 returns Engine.DefaultMaterial with ZERO heap writes (ReentrantFlag untouched).
    set(&mut x.vm, mic1, "Parent", Value::Object(Some(mic2))).unwrap();
    let before = counters(&x.vm);
    assert_eq!(
        x.vm.call(x.f_get_material, Some(mic2), vec![]).unwrap().ret,
        Value::Object(Some(def_mat))
    );
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, mic1, "ReentrantFlag").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x.vm, mic2, "ReentrantFlag").unwrap(), Some(Value::Bool(false)));

    // Unread MaterialInterface subclass -> NotRead.
    let other = make(&mut x.vm, x.mat_other, "UnreadMat");
    assert!(matches!(
        x.vm.call(x.f_get_material, Some(other), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
}

/// §6.12: Presentation natives (L14-R2) — exact no-op paths, NotPorted when OFF, state/returns/logs when ON.
#[test]
fn presentation_natives_headless_gating_and_noops() {
    let mut x = fx(ParityMode::Off);
    let wi = make(&mut x.vm, x.world_info, "WI");
    set(&mut x.vm, wi, "TimeSeconds", Value::Float(77.5)).unwrap();
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    x.vm.add_service(actors).unwrap();

    let psc = make(&mut x.vm, x.psc, "PSC_0");
    set(&mut x.vm, psc, "bCheckForKillWhileIdle", Value::Bool(true)).unwrap();
    let psc_cdo = x
        .vm
        .space
        .alloc(x.psc, "Default__ParticleSystemComponent", None, Origin::Default { class: x.psc })
        .unwrap();
    let tpl = make(&mut x.vm, x.object, "ParticleTpl");
    let emitter = make(&mut x.vm, x.emitter, "Emitter_0");
    let pool = make(&mut x.vm, x.emitter_pool, "Pool_0");
    let cue = make(&mut x.vm, x.object, "AkCue");
    let coord = make(&mut x.vm, x.effect_coord, "Coord");
    let target = make(&mut x.vm, x.plain_target, "Maya");
    let edef = make(&mut x.vm, x.effect_def, "Digistruct");
    set(&mut x.vm, edef, "EffectDuration", Value::Float(4.0)).unwrap();
    let loc = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
    let zero_ak = Value::structure(x.ak_info_sid, vec![Value::Int(0), Value::Object(None)]);

    // 1. Exact no-op paths succeed with HeadlessPresentation OFF and zero logs.
    let before = counters(&x.vm);
    x.vm.call(x.f_deactivate_sys, Some(psc_cdo), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
    // Emitter.SetTemplate with ParticleSystemComponent == None writes bDestroyOnSystemFinish unconditionally.
    x.vm.call(x.f_emitter_set_tpl, Some(emitter), vec![Value::Object(Some(tpl)), Value::Bool(true)]).unwrap();
    assert_eq!(get(&mut x.vm, emitter, "bDestroyOnSystemFinish").unwrap(), Some(Value::Bool(true)));
    // EmitterPool.SpawnEmitter(None, ...) -> None, zero writes.
    assert_eq!(
        x.vm.call(x.f_spawn_emitter, Some(pool), vec![Value::Object(None), loc.clone()]).unwrap().ret,
        Value::Object(None)
    );
    // StaticPlayWorldAkEvent(None, ...) -> zeroed AkPlayingInfo.
    assert_eq!(
        x.vm.call(x.f_play_world_ak, None, vec![Value::Object(None), loc.clone()]).unwrap().ret,
        zero_ak
    );
    // PushEffect with None target/def -> 0.0; PopEffect with empty Processes -> false.
    assert_eq!(
        x.vm.call(
            x.f_push_effect,
            Some(coord),
            vec![Value::Object(None), Value::Object(Some(edef)), Value::Object(None)]
        )
        .unwrap()
        .ret,
        Value::Float(0.0)
    );
    assert_eq!(
        x.vm.call(
            x.f_pop_effect,
            Some(coord),
            vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(None)]
        )
        .unwrap()
        .ret,
        Value::Bool(false)
    );
    assert!(x.vm.log.is_empty());

    // 2. Active paths refuse NotPorted with ZERO writes when HeadlessPresentation is OFF.
    set(&mut x.vm, emitter, "ParticleSystemComponent", Value::Object(Some(psc))).unwrap();
    set(
        &mut x.vm,
        coord,
        "Processes",
        Value::array(vec![Value::structure(x.proc_sid, vec![Value::Object(Some(target))])]),
    )
    .unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_deactivate_sys, Some(psc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        x.vm.call(x.f_emitter_set_tpl, Some(emitter), vec![Value::Object(Some(tpl)), Value::Bool(false)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        x.vm.call(x.f_spawn_emitter, Some(pool), vec![Value::Object(Some(tpl)), loc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        x.vm.call(x.f_play_world_ak, None, vec![Value::Object(Some(cue)), loc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        x.vm.call(
            x.f_push_effect,
            Some(coord),
            vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(target))]
        ),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        x.vm.call(
            x.f_pop_effect,
            Some(coord),
            vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(target))]
        ),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);

    // 3. Enable HeadlessPresentation (L14-R2) -> state updates, return values, and harness input log lines.
    enable_headless_presentation(&mut x.vm).unwrap();

    x.vm.call(x.f_deactivate_sys, Some(psc), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, psc, "bSuppressSpawning").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, psc, "bWasDeactivated").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, psc, "bCheckForKillWhileIdle").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x.vm, psc, "LastRenderTime").unwrap(), Some(Value::Float(77.5)));
    assert!(x.vm.log.iter().any(|l| l == DEACTIVATE_SYSTEM_HEADLESS_LINE));

    x.vm.call(x.f_emitter_set_tpl, Some(emitter), vec![Value::Object(Some(tpl)), Value::Bool(false)]).unwrap();
    assert_eq!(get(&mut x.vm, emitter, "bDestroyOnSystemFinish").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x.vm, psc, "Template").unwrap(), Some(Value::Object(Some(tpl))));
    assert!(x.vm.log.iter().any(|l| l == EMITTER_SET_TEMPLATE_HEADLESS_LINE));

    assert_eq!(
        x.vm.call(x.f_spawn_emitter, Some(pool), vec![Value::Object(Some(tpl)), loc.clone()]).unwrap().ret,
        Value::Object(None)
    );
    assert!(x.vm.log.iter().any(|l| l == SPAWN_EMITTER_HEADLESS_LINE));

    assert_eq!(
        x.vm.call(x.f_play_world_ak, None, vec![Value::Object(Some(cue)), loc]).unwrap().ret,
        zero_ak
    );
    assert!(x.vm.log.iter().any(|l| l == PLAY_WORLD_AK_EVENT_HEADLESS_LINE));

    // PushEffect returns EffectDuration * (1 - StartingPercent) = 4.0 * 0.75 = 3.0.
    assert_eq!(
        x.vm.call(
            x.f_push_effect,
            Some(coord),
            vec![
                Value::Object(Some(target)),
                Value::Object(Some(edef)),
                Value::Object(Some(target)),
                Value::Float(0.25),
            ]
        )
        .unwrap()
        .ret,
        Value::Float(3.0)
    );
    assert!(x.vm.log.iter().any(|l| l == PUSH_EFFECT_HEADLESS_LINE));

    // StartingPercent >= 1.0 clamps to 0.0.
    assert_eq!(
        x.vm.call(
            x.f_push_effect,
            Some(coord),
            vec![
                Value::Object(Some(target)),
                Value::Object(Some(edef)),
                Value::Object(Some(target)),
                Value::Float(1.5),
            ]
        )
        .unwrap()
        .ret,
        Value::Float(0.0)
    );

    // Untracked Processes entry (CoordinatedEffectProcess has no Threads field in this fixture):
    // #884 §4.6 requires write-free NotRead rather than guessing false/true.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(
            x.f_pop_effect,
            Some(coord),
            vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(target))]
        ),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
}

/// #884 r1+r2 alignment tests:
/// - GetVehicleLifetimeManager on NM_Client or absent WorldInfo with NO Actors service installed -> None, 0 writes.
/// - NotifySetCinematicMode with component-free vehicle succeeds without HeadlessPresentation (bHidden + bNetDirty,
///   0 logs), and a later vehicle refusal leaves earlier vehicles untouched.
/// - Emitter.SetTemplate conditional TickGroup = TG_PostUpdateWork when bPostUpdateTickGroup is true.
/// - PushEffect/PopEffect target-proxy check runs BEFORE TheDefinition == None; unloaded non-proxy Target succeeds;
///   negative EffectDuration + StartingPercent > 1.0 clamps to 0.0; tracked-slot PopEffect sets bPendingDelete + logs +
///   returns true on match and returns false write-free with 0 logs on miss.
#[test]
fn r2_884_vlm_cinematic_emitter_tick_group_and_coordinator_refinements() {
    // 1. GetVehicleLifetimeManager without Actors service: absent WorldInfo -> None; NM_Client -> None (0 writes).
    {
        let mut x = fx(ParityMode::Off);
        let g = make(&mut x.vm, x.globals, "Globals");
        let before = counters(&x.vm);
        assert_eq!(x.vm.call(x.f_get_vlm, Some(g), vec![]).unwrap().ret, Value::Object(None));
        assert_eq!(counters(&x.vm), before);

        // Provide WorldInfo via WorldInfo.Outer/Actors absent? Use WorldQuery? Actually resolve_world_info checks
        // receiver.WorldInfo or Actors::world_info. Give Globals a WorldInfo prop on a subclass with NM_Client!
        let wi = make(&mut x.vm, x.world_info, "ClientWI");
        set(&mut x.vm, wi, "NetMode", Value::Byte(3)).unwrap(); // NM_Client
        let g_with_wi_cls = def_class(
            &mut x.vm,
            "WillowGame.GlobalsWithWI",
            Some(x.globals),
            &[("WorldInfo", PropKind::Object { class: x.object }, 1)],
        );
        let g2 = make(&mut x.vm, g_with_wi_cls, "GlobalsClient");
        set(&mut x.vm, g2, "WorldInfo", Value::Object(Some(wi))).unwrap();
        let before = counters(&x.vm);
        assert_eq!(x.vm.call(x.f_get_vlm, Some(g2), vec![]).unwrap().ret, Value::Object(None));
        assert_eq!(counters(&x.vm), before);
    }

    // 2. NotifySetCinematicMode: component-free vehicle commits bHidden + bNetDirty with HeadlessPresentation OFF (0 logs);
    //    later vehicle with Components refuses NotPorted leaving earlier component-free vehicle completely untouched.
    {
        let mut x = fx(ParityMode::Off);
        let vlm_cls = x.vm.space.classes.by_path("WillowGame.VehicleLifetimeManager").unwrap();
        let vlm = make(&mut x.vm, vlm_cls, "VLM");
        let veh_empty = make(&mut x.vm, x.actor, "VehEmpty");
        let veh_comps = make(&mut x.vm, x.actor, "VehComps");
        let comp = make(&mut x.vm, x.prim_comp, "Comp");
        set(&mut x.vm, veh_comps, "Components", Value::array(vec![Value::Object(Some(comp))])).unwrap();

        // Component-free vehicle alone -> succeeds without HeadlessPresentation, writes bHidden + bNetDirty, 0 logs.
        set(&mut x.vm, vlm, "AllVehicles", Value::array(vec![Value::Object(Some(veh_empty))])).unwrap();
        x.vm.call(x.f_notify_cinematic, Some(vlm), vec![Value::Bool(true)]).unwrap();
        assert_eq!(get(&mut x.vm, veh_empty, "bHidden").unwrap(), Some(Value::Bool(true)));
        assert_eq!(get(&mut x.vm, veh_empty, "bNetDirty").unwrap(), Some(Value::Bool(true)));
        assert!(x.vm.log.is_empty());

        // [veh_empty (would change to false), veh_comps (has Components, HeadlessPresentation OFF)] -> NotPorted,
        // leaving veh_empty's bHidden == true and bNetDirty == false untouched!
        set(&mut x.vm, veh_empty, "bNetDirty", Value::Bool(false)).unwrap();
        set(&mut x.vm, veh_comps, "bHidden", Value::Bool(true)).unwrap();
        set(
            &mut x.vm,
            vlm,
            "AllVehicles",
            Value::array(vec![Value::Object(Some(veh_empty)), Value::Object(Some(veh_comps))]),
        )
        .unwrap();
        let before = counters(&x.vm);
        assert!(matches!(
            x.vm.call(x.f_notify_cinematic, Some(vlm), vec![Value::Bool(false)]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
        assert_eq!(counters(&x.vm), before);
        assert_eq!(get(&mut x.vm, veh_empty, "bHidden").unwrap(), Some(Value::Bool(true)));
        assert_eq!(get(&mut x.vm, veh_empty, "bNetDirty").unwrap(), Some(Value::Bool(false)));
    }

    // 3. Emitter.SetTemplate conditional TickGroup = TG_PostUpdateWork (3) when bPostUpdateTickGroup is true.
    {
        let mut x = fx(ParityMode::Off);
        enable_headless_presentation(&mut x.vm).unwrap();
        let emitter = make(&mut x.vm, x.emitter, "Emit");
        let psc = make(&mut x.vm, x.psc, "PSC");
        let tpl = make(&mut x.vm, x.object, "Tpl");
        set(&mut x.vm, emitter, "ParticleSystemComponent", Value::Object(Some(psc))).unwrap();
        set(&mut x.vm, emitter, "bPostUpdateTickGroup", Value::Bool(true)).unwrap();
        set(&mut x.vm, psc, "TickGroup", Value::Byte(0)).unwrap();

        x.vm.call(x.f_emitter_set_tpl, Some(emitter), vec![Value::Object(Some(tpl)), Value::Bool(true)]).unwrap();
        assert_eq!(get(&mut x.vm, psc, "Template").unwrap(), Some(Value::Object(Some(tpl))));
        assert_eq!(get(&mut x.vm, psc, "TickGroup").unwrap(), Some(Value::Byte(3)));
        assert_eq!(get(&mut x.vm, emitter, "bDestroyOnSystemFinish").unwrap(), Some(Value::Bool(true)));

        // Preflight atomicity: if bPostUpdateTickGroup is true and the component lacks TickGroup, SetTemplate refuses
        // write-free before modifying Template or bDestroyOnSystemFinish.
        let bare_psc_cls = def_class(
            &mut x.vm,
            "Engine.BarePSCNoTickGroup",
            Some(x.object),
            &[("Template", PropKind::Object { class: x.object }, 1)],
        );
        let bare_psc = make(&mut x.vm, bare_psc_cls, "BarePSC");
        let emitter2 = make(&mut x.vm, x.emitter, "EmitBare");
        set(&mut x.vm, emitter2, "ParticleSystemComponent", Value::Object(Some(bare_psc))).unwrap();
        set(&mut x.vm, emitter2, "bPostUpdateTickGroup", Value::Bool(true)).unwrap();
        let before = counters(&x.vm);
        assert!(x.vm.call(x.f_emitter_set_tpl, Some(emitter2), vec![Value::Object(Some(tpl)), Value::Bool(true)]).is_err());
        assert_eq!(counters(&x.vm), before);
        assert_eq!(get(&mut x.vm, bare_psc, "Template").unwrap(), Some(Value::Object(None)));
        assert_eq!(get(&mut x.vm, emitter2, "bDestroyOnSystemFinish").unwrap(), Some(Value::Bool(false)));
    }

    // 4. PushEffect & PopEffect: proxy target before TheDefinition == None, unloaded non-proxy target,
    //    negative EffectDuration + StartingPercent > 1.0 clamp, and tracked-slot PopEffect (true + bPendingDelete,
    //    false write-free on miss).
    {
        let mut x = fx(ParityMode::Off);
        enable_headless_presentation(&mut x.vm).unwrap();
        let obj_k = PropKind::Object { class: x.object };
        let proxy_cls = def_class(&mut x.vm, "WillowGame.StatusEffectProxyActor", Some(x.actor), &[]);
        let proxy = make(&mut x.vm, proxy_cls, "ProxyTarget");
        let edef = make(&mut x.vm, x.effect_def, "Def1");
        let edef2 = make(&mut x.vm, x.effect_def, "Def2");
        let owner = make(&mut x.vm, x.actor, "Owner");
        let other_owner = make(&mut x.vm, x.actor, "OtherOwner");
        let target = make(&mut x.vm, x.plain_target, "Target");
        let cold_target = x
            .vm
            .space
            .alloc_stand_in(x.plain_target, "ColdTarget", Origin::Resource { package: 0, index: -1 })
            .unwrap();

        // Build tracked-slot CoordinatedEffectProcess with Threads array of CoordinatedEffectThread.
        let thread_sid = def_struct(
            &mut x.vm,
            "WillowGame.WillowEffectCoordinator.CoordinatedEffectThread",
            &[
                ("EffectDefinition", obj_k.clone(), 1),
                ("EffectOwner", obj_k.clone(), 1),
                ("bPendingDelete", PropKind::Bool, 1),
            ],
        );
        let tracked_proc_sid = def_struct(
            &mut x.vm,
            "WillowGame.WillowEffectCoordinator.TrackedProcess",
            &[
                ("Target", obj_k.clone(), 1),
                ("Threads", PropKind::Array(Box::new(PropKind::Struct(thread_sid))), 1),
            ],
        );
        let tracked_coord_cls = def_class(
            &mut x.vm,
            "WillowGame.TrackedEffectCoordinator",
            Some(x.object),
            &[
                ("Processes", PropKind::Array(Box::new(PropKind::Struct(tracked_proc_sid))), 1),
                ("SupportedEffects", PropKind::Array(Box::new(obj_k)), 1),
            ],
        );
        let coord = make(&mut x.vm, tracked_coord_cls, "TrackedCoord");

        // 4a. Proxy target with TheDefinition == None -> write-free NotRead on BOTH PushEffect and PopEffect!
        let before = counters(&x.vm);
        assert!(matches!(
            x.vm.call(x.f_push_effect, Some(coord), vec![Value::Object(Some(proxy)), Value::Object(None), Value::Object(None)]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
        ));
        assert!(matches!(
            x.vm.call(x.f_pop_effect, Some(coord), vec![Value::Object(Some(proxy)), Value::Object(None), Value::Object(None)]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
        ));
        assert_eq!(counters(&x.vm), before);

        // 4b. Unloaded non-proxy Target succeeds in PushEffect; negative EffectDuration + StartingPercent > 1.0 clamps to 0.0!
        set(&mut x.vm, edef, "EffectDuration", Value::Float(4.0)).unwrap();
        let loads_before = x.vm.defs.load_transitions();
        assert_eq!(
            x.vm.call(
                x.f_push_effect,
                Some(coord),
                vec![Value::Object(Some(cold_target)), Value::Object(Some(edef)), Value::Object(Some(owner)), Value::Float(0.25)]
            )
            .unwrap()
            .ret,
            Value::Float(3.0)
        );
        assert_eq!(x.vm.defs.load_transitions(), loads_before, "PushEffect must not load Target");

        set(&mut x.vm, edef, "EffectDuration", Value::Float(-5.0)).unwrap();
        assert_eq!(
            x.vm.call(
                x.f_push_effect,
                Some(coord),
                vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(owner)), Value::Float(2.0)]
            )
            .unwrap()
            .ret,
            Value::Float(0.0)
        );
        assert_eq!(
            x.vm.call(
                x.f_push_effect,
                Some(coord),
                vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(owner)), Value::Float(f32::NAN)]
            )
            .unwrap()
            .ret,
            Value::Float(0.0)
        );

        // 4c. Tracked-slot PopEffect: miss returns false write-free with 0 logs; match sets bPendingDelete=true + logs + returns true;
        //     second call (already bPendingDelete=true) returns false write-free with 0 logs!
        let active_thread = Value::structure(
            thread_sid,
            vec![Value::Object(Some(edef)), Value::Object(Some(owner)), Value::Bool(false)],
        );
        let proc_entry = Value::structure(
            tracked_proc_sid,
            vec![Value::Object(Some(target)), Value::array(vec![active_thread])],
        );
        set(&mut x.vm, coord, "Processes", Value::array(vec![proc_entry])).unwrap();

        let log_before = x.vm.log.len();
        let writes_before = x.vm.space.heap.committed_writes();
        assert_eq!(
            x.vm.call(x.f_pop_effect, Some(coord), vec![Value::Object(Some(target)), Value::Object(Some(edef2)), Value::Object(Some(owner))])
                .unwrap()
                .ret,
            Value::Bool(false)
        );
        assert_eq!(
            x.vm.call(x.f_pop_effect, Some(coord), vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(other_owner))])
                .unwrap()
                .ret,
            Value::Bool(false)
        );
        assert_eq!(x.vm.space.heap.committed_writes(), writes_before, "miss must be write-free");
        assert_eq!(x.vm.log.len(), log_before, "miss must emit zero logs");

        // Matching call -> sets bPendingDelete = true, logs POP_EFFECT_HEADLESS_LINE, returns true.
        assert_eq!(
            x.vm.call(x.f_pop_effect, Some(coord), vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(owner))])
                .unwrap()
                .ret,
            Value::Bool(true)
        );
        assert_eq!(x.vm.log.last().map(String::as_str), Some(POP_EFFECT_HEADLESS_LINE));
        // Second call sees bPendingDelete == true -> returns false with 0 writes and 0 new logs.
        let log_after = x.vm.log.len();
        let writes_after = x.vm.space.heap.committed_writes();
        assert_eq!(
            x.vm.call(x.f_pop_effect, Some(coord), vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(Some(owner))])
                .unwrap()
                .ret,
            Value::Bool(false)
        );
        assert_eq!(x.vm.space.heap.committed_writes(), writes_after);
        assert_eq!(x.vm.log.len(), log_after);
    }
}

/// NATIVE_AI_CLEAR_STATE.md §2 (PR #913): `WillowPawn.IsSplitScreen()` ignores `this`, writes/loads nothing, returns
/// `false` for 0 or 1 local player and `true` for 2+ local players, and stays unbound in `Reference`.
#[test]
fn willow_pawn_is_split_screen_counts_local_players() {
    let mut x = fx(ParityMode::Off);
    let pawn = make(&mut x.vm, x.player_pawn, "Pawn");
    let pc1 = make(&mut x.vm, x.wpc, "PC1");
    let pc2 = make(&mut x.vm, x.wpc, "PC2");

    // 0 local players -> false, zero writes/loads (including with None receiver).
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_is_split_screen, Some(pawn), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(x.vm.call(x.f_is_split_screen, None, vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(counters(&x.vm), before);

    // Actors service with 1 local player -> false; with 2 local players -> true; zero writes/loads.
    let mut actors = Actors::new(x.actor);
    let wi = make(&mut x.vm, x.world_info, "WI");
    actors.place_world_info(wi).unwrap();
    actors.add_local_player(pc1).unwrap();
    let actors_svc = x.vm.add_service(actors).unwrap();
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_is_split_screen, Some(pawn), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(counters(&x.vm), before);

    actors_svc.borrow_mut().add_local_player(pc2).unwrap();
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_is_split_screen, Some(pawn), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(counters(&x.vm), before);
}

/// ParityMode::Reference binds nothing, and Off hit::Pack + go_down::register produces zero native shadows.
#[test]
fn reference_binds_nothing_and_off_has_zero_shadows() {
    let r = fx(ParityMode::Reference);
    for f in [
        r.f_get_skill_state,
        r.f_is_for_instigator,
        r.f_ne_iface,
        r.f_get_injured_def,
        r.f_get_hud_movie,
        r.f_start_fade,
        r.f_set_anchor,
        r.f_get_vlm,
        r.f_notify_cinematic,
        r.f_get_map_name,
        r.f_is_split_screen,
        r.f_get_bone_loc,
        r.f_set_rb_collides,
        r.f_get_material,
        r.f_deactivate_sys,
        r.f_emitter_set_tpl,
        r.f_spawn_emitter,
        r.f_play_world_ak,
        r.f_push_effect,
        r.f_pop_effect,
    ] {
        assert!(!r.vm.is_bound(f), "Reference must not bind {f:?}");
    }

    // Register full hit::Pack (which registers death, down, and go_down -> l14_respawn_tail) in Off and verify 0 shadows.
    let mut vm = empty_vm(ParityMode::Off);
    vm.audit_native_shadows();
    crate::hit::Pack.register(&mut vm).unwrap();
    let shadows = vm.native_shadows();
    assert!(shadows.is_empty(), "expected zero native shadows, got {shadows:?}");
}

/// Pre-Sol hardening: PopEffect validates `EffectDefinition` / `EffectID` / `Threads` scalar declarations upfront
/// (even when `Threads` is empty), and `GetInjuredDefinition` rejects non-scalar `PathComponentNames` (`array_dim != 1`).
#[test]
fn pop_effect_and_injured_override_path_reject_malformed_struct_field_decls() {
    let mut x = fx(ParityMode::Off);
    enable_headless_presentation(&mut x.vm).unwrap();
    let obj_k = PropKind::Object { class: x.object };
    let bad_thread_sid = def_struct(
        &mut x.vm,
        "Toy.BadCoordThread",
        &[
            ("EffectOwner", obj_k.clone(), 1),
            ("bPendingDelete", PropKind::Bool, 1),
            ("EffectID", PropKind::Int, 1),
        ],
    );
    let bad_proc_sid = def_struct(
        &mut x.vm,
        "Toy.BadCoordProc",
        &[
            ("Target", obj_k.clone(), 1),
            ("Threads", PropKind::Array(Box::new(PropKind::Struct(bad_thread_sid))), 1),
        ],
    );
    let bad_coord_cls = def_class(
        &mut x.vm,
        "Toy.BadEffectCoordinator",
        Some(x.object),
        &[
            ("Processes", PropKind::Array(Box::new(PropKind::Struct(bad_proc_sid))), 1),
            ("SupportedEffects", PropKind::Array(Box::new(obj_k.clone())), 1),
        ],
    );
    let coord = make(&mut x.vm, bad_coord_cls, "BadCoord");
    let tgt = make(&mut x.vm, x.plain_target, "Tgt");
    let edef = make(&mut x.vm, x.effect_def, "Def");
    let proc_v = Value::structure(bad_proc_sid, vec![Value::Object(Some(tgt)), Value::array(vec![])]);
    set(&mut x.vm, coord, "Processes", Value::array(vec![proc_v])).unwrap();

    let err = x
        .vm
        .call(
            x.f_pop_effect,
            Some(coord),
            vec![Value::Object(Some(tgt)), Value::Object(Some(edef)), Value::Object(None)],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "malformed EffectID decl must fail write-free: {err:?}");

    // Unsupported PathComponentNames declaration (e.g. non-name kind or fixed array of dynamic arrays) is rejected.
    for (name, kind, dim) in [
        ("Toy.BadPathInt", PropKind::Int, 1i32),
        ("Toy.BadPathArr2", PropKind::Array(Box::new(PropKind::Name)), 2i32),
    ] {
        let bad_path_sid = def_struct(&mut x.vm, name, &[("PathComponentNames", kind, dim)]);
        let bad_pc_cls = def_class(
            &mut x.vm,
            &format!("{name}PC"),
            Some(x.object),
            &[
                ("CharacterInjuredDefinition", obj_k.clone(), 1),
                ("CharacterInjuredDefinitionOverride", obj_k.clone(), 1),
                ("InjuredDefOverridePath", PropKind::Struct(bad_path_sid), 1),
            ],
        );
        let bad_pc = make(&mut x.vm, bad_pc_cls, "BadPC");
        let ctrl = make(&mut x.vm, x.wpc, "Ctrl");
        let pawn = make(&mut x.vm, x.player_pawn, "Pawn");
        set(&mut x.vm, pawn, "UseInjuredDefinitionOverride", Value::Int(1)).unwrap();
        set(&mut x.vm, ctrl, "PlayerClass", Value::Object(Some(bad_pc))).unwrap();
        set(&mut x.vm, ctrl, "Pawn", Value::Object(Some(pawn))).unwrap();
        let err = x.vm.call(x.f_get_injured_def, Some(ctrl), vec![]).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "malformed PathComponentNames {name} must fail: {err:?}");
    }
}

/// Pre-Sol hardening: forward-declared (undefined) return structs return `VmError::Script` write-free instead of
/// panicking inside `ClassTable::zero_value`.
#[test]
fn undefined_struct_layout_returns_script_error_instead_of_panicking() {
    let mut x = fx(ParityMode::Off);
    let forward_sid = x.vm.space.classes.declare_struct("Toy.ForwardOnlyStruct").unwrap();
    let ret = PropertyDecl::new(x.vm.space.names.intern("ReturnValue"), PropKind::Struct(forward_sid));
    let cue_param = PropertyDecl::new(
        x.vm.space.names.intern("SoundCue"),
        PropKind::Object { class: x.object },
    )
    .with_flags(PropertyDecl::PARAM);
    let loc_param = PropertyDecl::new(
        x.vm.space.names.intern("SoundLocation"),
        PropKind::Struct(x.vector_sid),
    )
    .with_flags(PropertyDecl::PARAM);
    let f = x
        .vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.ToyForwardWorldSound.StaticPlayWorldAkEvent").unwrap(),
                "ToyForwardWorldSound.StaticPlayWorldAkEvent",
            )
            .with_static(true)
            .with_params(vec![cue_param, loc_param])
            .with_result(ret),
        )
        .unwrap();
    x.vm.register_native_for(f, Rc::new(static_play_world_ak_event)).unwrap();
    let zero_loc = x.vm.space.classes.zero_value(&PropKind::Struct(x.vector_sid));
    let before = counters(&x.vm);
    let err = x.vm.call(f, None, vec![Value::Object(None), zero_loc]).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("not defined")), "{err:?}");
    assert_eq!(counters(&x.vm), before);
}

#[test]
fn pop_effect_propagates_stale_definition_handle_write_free() {
    let mut x = fx(ParityMode::Off);
    enable_headless_presentation(&mut x.vm).unwrap();
    let obj_k = PropKind::Object { class: x.object };
    let thread_sid = def_struct(
        &mut x.vm,
        "Toy.StaleDefThread",
        &[
            ("EffectOwner", obj_k.clone(), 1),
            ("bPendingDelete", PropKind::Bool, 1),
            ("EffectDefinition", obj_k.clone(), 1),
        ],
    );
    let proc_sid = def_struct(
        &mut x.vm,
        "Toy.StaleDefProc",
        &[
            ("Target", obj_k.clone(), 1),
            ("Threads", PropKind::Array(Box::new(PropKind::Struct(thread_sid))), 1),
        ],
    );
    let coord_cls = def_class(
        &mut x.vm,
        "Toy.StaleDefCoord",
        Some(x.object),
        &[
            ("Processes", PropKind::Array(Box::new(PropKind::Struct(proc_sid))), 1),
            ("SupportedEffects", PropKind::Array(Box::new(obj_k)), 1),
        ],
    );
    let coord = make(&mut x.vm, coord_cls, "StaleDefCoord");
    let tgt = make(&mut x.vm, x.plain_target, "Tgt");
    let stale_def = make(&mut x.vm, x.effect_def, "StaleDef");
    x.vm.space.free(stale_def).unwrap();
    let proc_v = Value::structure(proc_sid, vec![Value::Object(Some(tgt)), Value::array(vec![])]);
    set(&mut x.vm, coord, "Processes", Value::array(vec![proc_v])).unwrap();

    let before = counters(&x.vm);
    let err = x
        .vm
        .call(
            x.f_pop_effect,
            Some(coord),
            vec![Value::Object(Some(tgt)), Value::Object(Some(stale_def)), Value::Object(None)],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::Heap(_)), "stale TheDefinition must propagate HeapError: {err:?}");
    assert_eq!(counters(&x.vm), before, "stale handle refusal must be write-free");
}

/// Pre-Sol deep audit fixes on PR #887 (Findings 3, 4, 5, 6, 7, 9):
/// - F3: GetVehicleLifetimeManager rejects incompatible TheVehicleLifetimeManager class BEFORE spawning (no orphan).
/// - F4: GetStreamingPersistentMapName rejects >64-hop outer chains instead of truncating.
/// - F5: PSC.DeactivateSystem recognizes subobject templates owned by a CDO.
/// - F6: Foreign NameId in GetBoneLocation / GetInjuredDefinition returns VmError::Script without panicking.
/// - F7: Unrelated Vector/Rotator StructIds rejected by SpawnEmitter and StaticPlayWorldAkEvent.
/// - F9: Pawn.SetAnchor(None) with OldAnchor.AnchoredPawn != Some(me) succeeds without WorldInfo.
#[test]
fn pre_sol_hardening_vlm_outer_depth_template_nameid_structid_and_anchor() {
    // F3: incompatible TheVehicleLifetimeManager field class fails before actors::spawn (0 actors spawned).
    {
        let mut x = fx(ParityMode::Off);
        let wi = make(&mut x.vm, x.world_info, "WI");
        set(&mut x.vm, wi, "NetMode", Value::Byte(0)).unwrap();
        let actors = x.vm.add_service(ow_world::actors::Actors::new(x.actor)).unwrap();
        actors.borrow_mut().place_world_info(wi).unwrap();
        let bad_globals_cls = def_class(
            &mut x.vm,
            "Test.BadVlmGlobals",
            Some(x.object),
            &[("TheVehicleLifetimeManager", PropKind::Object { class: x.world_info }, 1)],
        );
        let g = make(&mut x.vm, bad_globals_cls, "BadGlobals");
        let before = counters(&x.vm);
        let err = x.vm.call(x.f_get_vlm, Some(g), vec![]).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "expected Script error, got {err:?}");
        assert_eq!(counters(&x.vm), before, "no writes or orphan spawns allowed");
        assert_eq!(actors.borrow().list().len(), 1, "only WorldInfo may exist in Actors (no orphan VLM)");
    }

    // F4: GetStreamingPersistentMapName refuses >64-hop outer chain instead of returning an intermediate object.
    {
        let mut x = fx(ParityMode::Off);
        let wi = make(&mut x.vm, x.world_info, "WI");
        let deep_level = make(&mut x.vm, x.object, "DeepLevel");
        // Build chain from deep_level outward 66 hops.
        let mut cur = deep_level;
        for i in 0..66 {
            let next = make(&mut x.vm, x.object, &format!("Chain_{i}"));
            x.vm.space.heap.get_mut(cur).unwrap().outer = Some(next);
            cur = next;
        }
        set(&mut x.vm, wi, "CommittedPersistentLevel", Value::Object(Some(deep_level))).unwrap();
        let err = x.vm.call(x.f_get_map_name, Some(wi), vec![]).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("depth exceeded")),
            "expected NotRead depth exceeded, got {err:?}"
        );
    }

    // F5: PSC.DeactivateSystem treats a subobject owned by a CDO as a template (no-op without HeadlessPresentation or WorldInfo).
    {
        let mut x = fx(ParityMode::Off);
        let cdo = x
            .vm
            .space
            .alloc(x.actor, "Default__WillowPlayerPawn", None, Origin::Default { class: x.actor })
            .unwrap();
        let sub_psc = x
            .vm
            .space
            .alloc(x.psc, "ParticleComp_0", Some(cdo), Origin::Runtime)
            .unwrap();
        let before = counters(&x.vm);
        x.vm.call(x.f_deactivate_sys, Some(sub_psc), vec![]).unwrap();
        assert_eq!(counters(&x.vm), before, "subobject template inside CDO must be a write-free no-op");
    }

    // F6: foreign NameId in GetBoneLocation & GetInjuredDefinition returns VmError::Script without panicking.
    {
        let mut x = fx(ParityMode::Off);
        let mut foreign_names = ow_object::names::NameTable::new();
        for i in 0..500 {
            foreign_names.intern(&format!("Foreign{i}Name"));
        }
        let foreign_id = foreign_names.intern("ForeignBone");
        let skel = make(&mut x.vm, x.skel_comp, "SkelComp");
        let err = x.vm.call(x.f_get_bone_loc, Some(skel), vec![Value::Name(foreign_id)]).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "foreign BoneName must return Script error, got {err:?}");

        let wpc = make(&mut x.vm, x.wpc, "WPC");
        let pc = make(&mut x.vm, x.player_class_def, "PC");
        let pawn = make(&mut x.vm, x.player_pawn, "Pawn");
        set(&mut x.vm, wpc, "PlayerClass", Value::Object(Some(pc))).unwrap();
        set(&mut x.vm, wpc, "Pawn", Value::Object(Some(pawn))).unwrap();
        set(&mut x.vm, pawn, "UseInjuredDefinitionOverride", Value::Int(1)).unwrap();
        let bad_path = Value::structure(x.nbop_sid, vec![Value::array(vec![Value::Name(foreign_id)]), Value::Byte(0)]);
        set(&mut x.vm, pc, "InjuredDefOverridePath", bad_path).unwrap();
        let err = x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "foreign PathComponentNames NameId must return Script error, got {err:?}");
    }

    // F7: unrelated Vector/Rotator StructIds rejected by SpawnEmitter and StaticPlayWorldAkEvent.
    {
        let mut x = fx(ParityMode::Off);
        let fake_vec_sid = def_struct(
            &mut x.vm,
            "Test.FakeVec3",
            &[("X", PropKind::Float, 1), ("Y", PropKind::Float, 1), ("Z", PropKind::Float, 1)],
        );
        let fake_rot_sid = def_struct(
            &mut x.vm,
            "Test.FakeRot3",
            &[("Pitch", PropKind::Int, 1), ("Yaw", PropKind::Int, 1), ("Roll", PropKind::Int, 1)],
        );
        let fake_vec = Value::structure(fake_vec_sid, vec![Value::Float(0.0); 3]);
        let fake_rot = Value::structure(fake_rot_sid, vec![Value::Int(0); 3]);
        let real_vec = Value::structure(x.vector_sid, vec![Value::Float(0.0); 3]);
        let pool = make(&mut x.vm, x.emitter_pool, "Pool");

        let err = x
            .vm
            .call(x.f_spawn_emitter, Some(pool), vec![Value::Object(None), fake_vec.clone()])
            .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "SpawnEmitter must reject unrelated Vector struct: {err:?}");
        let err = x
            .vm
            .call(x.f_spawn_emitter, Some(pool), vec![Value::Object(None), real_vec, fake_rot])
            .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "SpawnEmitter must reject unrelated Rotator struct: {err:?}");
        let err = x
            .vm
            .call(x.f_play_world_ak, None, vec![Value::Object(None), fake_vec])
            .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "StaticPlayWorldAkEvent must reject unrelated Vector struct: {err:?}");
    }

    // F9: Pawn.SetAnchor(None) when OldAnchor.AnchoredPawn != Some(me) succeeds without WorldInfo.
    {
        let mut x = fx(ParityMode::Off);
        let pawn = make(&mut x.vm, x.player_pawn, "Pawn");
        let other = make(&mut x.vm, x.player_pawn, "OtherPawn");
        let old_nav = make(&mut x.vm, x.nav_point, "OldNav");
        set(&mut x.vm, old_nav, "AnchoredPawn", Value::Object(Some(other))).unwrap();
        set(&mut x.vm, pawn, "Anchor", Value::Object(Some(old_nav))).unwrap();
        // No WorldInfo on pawn, Actors, or CombatState: must still clear Pawn.Anchor cleanly!
        x.vm.call(x.f_set_anchor, Some(pawn), vec![Value::Object(None)]).unwrap();
        assert_eq!(get(&mut x.vm, pawn, "Anchor").unwrap(), Some(Value::Object(None)));
        assert_eq!(get(&mut x.vm, old_nav, "AnchoredPawn").unwrap(), Some(Value::Object(Some(other))));
    }
}

/// Pre-Sol deep audit fixes on PR #887 (Findings 2 & 8):
/// - F2: `is_coordinator_target_proxy` refuses write-free with `NotRead` when `ICoordinatedEffectTargetProxy` or
///   `target`'s class body is not decoded in `CodeIndex`, instead of silently returning `Ok(false)`.
/// - F8: `GetInjuredDefinition`, `MaterialInterface.GetMaterial`, and `PushEffect` refuse write-free with `NotRead`
///   when `DefStore` skipped decoding their cooked definition properties (`CharacterInjuredDefinition`, `Parent`,
///   `EffectDuration`).
#[test]
fn pre_sol_hardening_undecoded_proxy_interface_and_skipped_def_properties() {
    use ow_package::testkit::ints;

    let dir = std::env::temp_dir().join(format!(
        "ow-l14-presol-f2-f8-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let wg = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "IntProperty",
            "FloatProperty",
            "ArrayProperty",
            "StructProperty",
            "NameProperty",
        ]);
        let obj = t.class("Object", 0);
        let _iface = t.class("ICoordinatedEffectTargetProxy", obj);
        let actor = t.class("Actor", obj);
        let name_path = {
            let mut e = ow_package::testkit::Export::new(t.import("ScriptStruct"), "NameBasedObjectPath", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Name", name_path, "PathComponentNames", 0, 0);
        let pc_def = t.class("PlayerClassDefinition", obj);
        t.prop("Object", pc_def, "CharacterInjuredDefinition", 0, obj);
        t.prop("Object", pc_def, "CharacterInjuredDefinitionOverride", 0, obj);
        t.prop("Struct", pc_def, "InjuredDefOverridePath", 0, name_path);
        let wpc = t.class("WillowPlayerController", obj);
        t.prop("Object", wpc, "PlayerClass", 0, pc_def);
        t.prop("Object", wpc, "Pawn", 0, obj);
        let mat_iface = t.class("MaterialInterface", obj);
        let mat_inst = t.class("MaterialInstance", mat_iface);
        t.prop("Object", mat_inst, "Parent", 0, mat_iface);
        let eff_def = t.class("CoordinatedEffectDefinition", obj);
        t.prop("Float", eff_def, "EffectDuration", 0, 0);
        let proc_st = {
            let mut e = ow_package::testkit::Export::new(t.import("ScriptStruct"), "CoordinatedEffectProcess", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", proc_st, "Target", 0, obj);
        let coord = t.class("WillowEffectCoordinator", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, coord, "Processes", "Struct", proc_st);
        ow_package::testkit::reflect::toy_array_of(&mut t, coord, "SupportedEffects", "Object", eff_def);
        let _ = actor;
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let pc_imp = t.p.add_import("Core", "Class", pkg, "PlayerClassDefinition");
        let mi_imp = t.p.add_import("Core", "Class", pkg, "MaterialInstance");
        let ed_imp = t.p.add_import("Core", "Class", pkg, "CoordinatedEffectDefinition");

        // PlayerClassDefinition with skipped CharacterInjuredDefinition (malformed 1-byte ObjectProperty).
        let mut pc_body = ints(&[0]);
        pc_body.extend(t.p.tag("CharacterInjuredDefinition", "ObjectProperty", &[0x01]));
        pc_body.extend_from_slice(&t.none);
        t.p.add_export(pc_imp, "PC_Skipped", pc_body);

        // MaterialInstance with skipped Parent (malformed 1-byte ObjectProperty).
        let mut mi_body = ints(&[0]);
        mi_body.extend(t.p.tag("Parent", "ObjectProperty", &[0x01]));
        mi_body.extend_from_slice(&t.none);
        t.p.add_export(mi_imp, "MI_Skipped", mi_body);

        // CoordinatedEffectDefinition with skipped EffectDuration (malformed 1-byte FloatProperty).
        let mut ed_body = ints(&[0]);
        ed_body.extend(t.p.tag("EffectDuration", "FloatProperty", &[0x01]));
        ed_body.extend_from_slice(&t.none);
        t.p.add_export(ed_imp, "ED_Skipped", ed_body);

        t.build()
    };
    // Also put `MaterialInterface` and `MaterialInstance` under `Engine.upk` for GetMaterial's `Engine.MaterialInstance` check.
    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        let mat_iface = t.class("MaterialInterface", obj);
        let _mat = t.class("Material", mat_iface);
        let mat_inst = t.class("MaterialInstance", mat_iface);
        t.prop("Object", mat_inst, "Parent", 0, mat_iface);
        t.build()
    };
    let eng_data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let mi_imp = t.p.add_import("Core", "Class", pkg, "MaterialInstance");
        let mut mi_body = ints(&[0]);
        mi_body.extend(t.p.tag("Parent", "ObjectProperty", &[0x01]));
        mi_body.extend_from_slice(&t.none);
        t.p.add_export(mi_imp, "MI_EngSkipped", mi_body);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("WillowGame.upk", wg.as_slice()),
            ("GD_L14Skipped.upk", data.as_slice()),
            ("GD_L14EngSkipped.upk", eng_data.as_slice()),
        ],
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
    enable_headless_presentation(&mut vm).unwrap();

    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let coord_cls = vm.find_class("WillowGame.WillowEffectCoordinator").unwrap();
    let actor_cls = vm.find_class("WillowGame.Actor").unwrap();
    let _proxy_iface = vm.find_class("WillowGame.ICoordinatedEffectTargetProxy").unwrap();
    let eng_mi_cls = vm.find_class("Engine.MaterialInstance").unwrap();

    let obj_cls = vm.find_class("WillowGame.Object").unwrap();
    let obj_k = PropKind::Object { class: obj_cls };
    let f_get_inj = def_native(&mut vm, GET_INJURED_DEFINITION, wpc_cls, &[], Some(obj_k.clone()));
    let f_get_mat = def_native(&mut vm, MATERIAL_INTERFACE_GET_MATERIAL, eng_mi_cls, &[], Some(obj_k.clone()));
    let f_push = def_native(
        &mut vm,
        EFFECT_COORDINATOR_PUSH,
        coord_cls,
        &[
            ("Target", obj_k.clone(), false),
            ("TheDefinition", obj_k.clone(), false),
            ("EffectOwner", obj_k.clone(), false),
            ("StartingPercent", PropKind::Float, true),
            ("IgnoreInstanceData", PropKind::Name, true),
            ("bViaReplication", PropKind::Bool, true),
            ("EffectCompleteDelegate", PropKind::Delegate, true),
        ],
        Some(PropKind::Float),
    );
    let f_pop = def_native(
        &mut vm,
        EFFECT_COORDINATOR_POP,
        coord_cls,
        &[
            ("Target", obj_k.clone(), false),
            ("TheDefinition", obj_k.clone(), false),
            ("EffectOwner", obj_k, false),
            ("IncludeChainedEffects", PropKind::Bool, true),
        ],
        Some(PropKind::Bool),
    );
    vm.register_native_for(f_get_inj, Rc::new(get_injured_definition)).unwrap();
    vm.register_native_for(f_get_mat, Rc::new(material_interface_get_material)).unwrap();
    vm.register_native_for(f_push, Rc::new(effect_coordinator_push)).unwrap();
    vm.register_native_for(f_pop, Rc::new(effect_coordinator_pop)).unwrap();

    // F2: synthetic WillowGame.ICoordinatedEffectTargetProxy & Actor have !body_decoded() in CodeIndex ->
    // PushEffect & PopEffect must refuse write-free with NotRead rather than silently returning Ok(false).
    let coord = make(&mut vm, coord_cls, "Coord");
    let target = make(&mut vm, actor_cls, "UndecodedTarget");
    let before = counters(&vm);
    let err_push = vm
        .call(f_push, Some(coord), vec![Value::Object(Some(target)), Value::Object(None), Value::Object(None)])
        .unwrap_err();
    assert!(
        matches!(err_push, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("ICoordinatedEffectTargetProxy")),
        "expected NotRead on undecoded proxy interface in PushEffect, got {err_push:?}"
    );
    let err_pop = vm
        .call(f_pop, Some(coord), vec![Value::Object(Some(target)), Value::Object(None), Value::Object(None)])
        .unwrap_err();
    assert!(
        matches!(err_pop, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("ICoordinatedEffectTargetProxy")),
        "expected NotRead on undecoded proxy interface in PopEffect, got {err_pop:?}"
    );
    assert_eq!(counters(&vm), before);

    // F8a: GetInjuredDefinition refuses write-free on skipped CharacterInjuredDefinition.
    let pc_skipped = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_L14Skipped.PC_Skipped").unwrap())
        .unwrap()
        .unwrap();
    let wpc = make(&mut vm, wpc_cls, "WPC");
    set(&mut vm, wpc, "PlayerClass", Value::Object(Some(pc_skipped))).unwrap();
    let before = counters(&vm);
    let err = vm.call(f_get_inj, Some(wpc), vec![]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "expected NotRead on skipped CharacterInjuredDefinition, got {err:?}"
    );
    assert_eq!(counters(&vm), before);

    // F8b: MaterialInterface.GetMaterial refuses write-free on skipped MaterialInstance.Parent.
    let mi_skipped = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_L14EngSkipped.MI_EngSkipped").unwrap())
        .unwrap()
        .unwrap();
    let before = counters(&vm);
    let err = vm.call(f_get_mat, Some(mi_skipped), vec![]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "expected NotRead on skipped MaterialInstance.Parent, got {err:?}"
    );
    assert_eq!(counters(&vm), before);

    // F8c: PushEffect refuses write-free on skipped CoordinatedEffectDefinition.EffectDuration
    // (use a synthetic non-CodeIndex target so proxy check passes and we reach EffectDuration!).
    let ed_skipped = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_L14Skipped.ED_Skipped").unwrap())
        .unwrap()
        .unwrap();
    let plain_target_cls = def_class(&mut vm, "Test.PlainTarget", None, &[]);
    let plain_target = make(&mut vm, plain_target_cls, "PlainTarget");
    let before = counters(&vm);
    let err = vm
        .call(
            f_push,
            Some(coord),
            vec![Value::Object(Some(plain_target)), Value::Object(Some(ed_skipped)), Value::Object(None)],
        )
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "expected NotRead on skipped EffectDuration, got {err:?}"
    );
    assert_eq!(counters(&vm), before);

    let _ = std::fs::remove_dir_all(&dir);
}

/// PR #887 Sol r1 finding 1: `GetInjuredDefinition` accepts cooked fixed-size `NameBasedObjectPath.PathComponentNames`
/// (`Name[6]`, `array_dim == 6`): all-`None` returns base `CharacterInjuredDefinition`, a non-empty name in the last
/// slot (index 5) refuses write-free `NotRead`, and a foreign `NameId` in slot 5 fails with `VmError::Script`.
#[test]
fn sol_r1_get_injured_definition_cooked_fixed_name_array_6() {
    let mut x = fx(ParityMode::Off);
    let obj_k = PropKind::Object { class: x.object };
    let nbop6_sid = def_struct(
        &mut x.vm,
        "Toy.CookedNameBasedObjectPath6",
        &[
            ("PathComponentNames", PropKind::Name, 6),
            ("IsSubobjectMask", PropKind::Byte { enum_: None }, 1),
        ],
    );
    let pc6_cls = def_class(
        &mut x.vm,
        "Toy.CookedPlayerClass6",
        Some(x.object),
        &[
            ("CharacterInjuredDefinition", obj_k.clone(), 1),
            ("CharacterInjuredDefinitionOverride", obj_k, 1),
            ("InjuredDefOverridePath", PropKind::Struct(nbop6_sid), 1),
        ],
    );
    let base_inj = make(&mut x.vm, x.injured_def, "BaseInj6");
    let pc = make(&mut x.vm, pc6_cls, "PC6");
    let wpc = make(&mut x.vm, x.wpc, "WPC6");
    let pawn = make(&mut x.vm, x.player_pawn, "Pawn6");
    set(&mut x.vm, pc, "CharacterInjuredDefinition", Value::Object(Some(base_inj))).unwrap();
    set(&mut x.vm, pawn, "UseInjuredDefinitionOverride", Value::Int(1)).unwrap();
    set(&mut x.vm, wpc, "PlayerClass", Value::Object(Some(pc))).unwrap();
    set(&mut x.vm, wpc, "Pawn", Value::Object(Some(pawn))).unwrap();

    // (a) All 6 fixed slots None -> returns base CharacterInjuredDefinition with zero writes.
    let none_name = x.vm.space.names.intern("None");
    let empty_path = Value::structure(
        nbop6_sid,
        vec![
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Byte(0),
        ],
    );
    set(&mut x.vm, pc, "InjuredDefOverridePath", empty_path).unwrap();
    let before = counters(&x.vm);
    assert_eq!(
        x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap().ret,
        Value::Object(Some(base_inj))
    );
    assert_eq!(counters(&x.vm), before);

    // (b) Slots 0..5 None, last slot (index 5) non-empty -> refuses write-free NotRead.
    let leaf_name = x.vm.space.names.intern("InjuredOverrideLeaf");
    let last_slot_path = Value::structure(
        nbop6_sid,
        vec![
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(leaf_name),
            Value::Byte(0),
        ],
    );
    set(&mut x.vm, pc, "InjuredDefOverridePath", last_slot_path).unwrap();
    let before = counters(&x.vm);
    let err = x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("InjuredDefOverridePath")),
        "expected NotRead on non-empty slot 5, got {err:?}"
    );
    assert_eq!(counters(&x.vm), before);

    // (c) Foreign NameId in slot 5 -> VmError::Script without panicking.
    let mut other_names = ow_object::names::NameTable::new();
    let mut foreign = other_names.intern("Foreign0Name");
    for i in 1..2048 {
        foreign = other_names.intern(&format!("Foreign{i}Name"));
    }
    let bad_slot_path = Value::structure(
        nbop6_sid,
        vec![
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(none_name),
            Value::Name(foreign),
            Value::Byte(0),
        ],
    );
    set(&mut x.vm, pc, "InjuredDefOverridePath", bad_slot_path).unwrap();
    let err = x.vm.call(x.f_get_injured_def, Some(wpc), vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error for foreign NameId, got {err:?}");
}

/// PR #887 Sol r1 finding 3: `WillowGlobals.GetVehicleLifetimeManager` prevents duplicate manager spawns when
/// (a) a spawn callback (`PostBeginPlay`) re-enters `GetVehicleLifetimeManager`, or (b) `PostBeginPlay` aborts with
/// `VmError::StepLimit` after `Actors` insertion and the caller retries.
#[test]
fn sol_r1_get_vehicle_lifetime_manager_reentrant_and_failed_retry_no_duplicates() {
    use ow_package::testkit::script::FunctionSpec;
    const FUNC_NATIVE: u32 = 0x0400;

    fn vlm_callback_fixture() -> (Vm, PathBuf, ObjRef, ObjRef, FuncId, FuncId) {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-l14-vlm-reentry-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let core = {
            let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "FloatProperty", "IntProperty"]);
            let obj = real_decoded_class(&mut t, "Object", 0, 1, 2, &[]);
            let vec_s = toy_struct(&mut t, obj, "Vector", None);
            t.prop("Float", vec_s, "X", 0, 0);
            t.prop("Float", vec_s, "Y", 0, 0);
            t.prop("Float", vec_s, "Z", 0, 0);
            let rot_s = toy_struct(&mut t, obj, "Rotator", None);
            t.prop("Int", rot_s, "Pitch", 0, 0);
            t.prop("Int", rot_s, "Yaw", 0, 0);
            t.prop("Int", rot_s, "Roll", 0, 0);
            t.build()
        };
        let engine = {
            let mut t = ScriptToy::with_imports(&[
                "Class",
                "ObjectProperty",
                "BoolProperty",
                "ByteProperty",
                "FloatProperty",
                "StructProperty",
                "ArrayProperty",
            ]);
            let c = t.p.add_import("Core", "Package", 0, "Core");
            let obj = t.p.add_import("Core", "Class", c, "Object");
            let vec_s = t.p.add_import("Core", "ScriptStruct", obj, "Vector");
            let rot_s = t.p.add_import("Core", "ScriptStruct", obj, "Rotator");
            let actor = real_decoded_class(&mut t, "Actor", obj, obj, 2, &[]);
            t.prop("Object", actor, "WorldInfo", 0, obj);
            t.prop("Object", actor, "Owner", 0, obj);
            t.prop("Object", actor, "Instigator", 0, obj);
            t.prop("Object", actor, "Base", 0, obj);
            t.prop("Byte", actor, "Role", 0, 0);
            t.prop("Float", actor, "CreationTime", 0, 0);
            t.prop("Struct", actor, "Location", 0, vec_s);
            t.prop("Struct", actor, "Rotation", 0, rot_s);
            for flag in [
                "bStatic",
                "bNoDelete",
                "bDeleteMe",
                "bPendingDelete",
                "bNetTemporary",
                "bHidden",
                "bNetDirty",
                "bCollideWorld",
                "bCollideWhenPlacing",
                "bCollideActors",
                "bShouldBaseAtStartup",
            ] {
                t.prop("Bool", actor, flag, 0, 0);
            }
            toy_array_of(&mut t, actor, "Components", "Object", obj);
            toy_array_of(&mut t, actor, "AllComponents", "Object", obj);
            toy_array_of(&mut t, actor, "Attached", "Object", obj);
            toy_array_of(&mut t, actor, "Touching", "Object", obj);
            toy_array_of(&mut t, actor, "GeneratedEvents", "Object", obj);
            t.build()
        };
        let willow = {
            let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "BoolProperty", "ArrayProperty"]);
            let c = t.p.add_import("Core", "Package", 0, "Core");
            let obj = t.p.add_import("Core", "Class", c, "Object");
            let eng = t.p.add_import("Core", "Package", 0, "Engine");
            let actor = t.p.add_import("Core", "Class", eng, "Actor");
            let vlm = real_decoded_class(&mut t, "VehicleLifetimeManager", actor, obj, 2, &[]);
            t.prop("Bool", vlm, "Initialized", 0, 0);
            toy_array_of(&mut t, vlm, "AllVehicles", "Object", obj);
            t.function(vlm, "PostBeginPlay", &[], None, &[], &FunctionSpec::new(FUNC_NATIVE, "PostBeginPlay"), |_| None);
            t.build()
        };
        let files = [
            ("Core.upk", core.as_slice()),
            ("Engine.upk", engine.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ];
        let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        vm.add_service(CombatState::default()).unwrap();
        let object = vm.find_class("Core.Object").unwrap();
        let actor = vm.find_class("Engine.Actor").unwrap();
        let obj_k = PropKind::Object { class: object };
        let e_net_mode = def_enum(
            &mut vm,
            "Engine.WorldInfo.ENetMode",
            &["NM_Standalone", "NM_DedicatedServer", "NM_ListenServer", "NM_Client"],
        );
        let world_info_cls = def_class(
            &mut vm,
            "Engine.WorldInfo",
            Some(actor),
            &[
                ("TimeSeconds", PropKind::Float, 1),
                ("NetMode", PropKind::Byte { enum_: Some(e_net_mode) }, 1),
            ],
        );
        let globals_cls = def_class(
            &mut vm,
            "WillowGame.WillowGlobals",
            Some(object),
            &[("TheVehicleLifetimeManager", obj_k.clone(), 1)],
        );
        let f_get_vlm = def_native(&mut vm, GET_VEHICLE_LIFETIME_MANAGER, globals_cls, &[], Some(obj_k));
        register(&mut vm).unwrap();

        let wi = make(&mut vm, world_info_cls, "WI");
        let mut actors = Actors::new(actor);
        actors.place_world_info(wi).unwrap();
        actors.begin_play();
        vm.add_service(actors).unwrap();
        let g = make(&mut vm, globals_cls, "Globals");
        let f_pbp = vm.find_function("WillowGame.VehicleLifetimeManager.PostBeginPlay").unwrap();
        (vm, dir, wi, g, f_get_vlm, f_pbp)
    }

    // (a) Re-entrant GetVehicleLifetimeManager inside VehicleLifetimeManager.PostBeginPlay.
    {
        let (mut vm, dir, _wi, g, f_get_vlm, f_pbp) = vlm_callback_fixture();
        vm.register_native_for(
            f_pbp,
            Rc::new(move |c| {
                let _ = c.vm.call(f_get_vlm, Some(g), vec![])?;
                Ok(Value::None)
            }),
        )
        .unwrap();

        let err = vm.call(f_get_vlm, Some(g), vec![]).unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotPorted
                        && n.what.starts_with("stopped after partial writes: ")
                        && n.what.contains("re-entrant")
            ),
            "expected partial-writes NotPorted on re-entrant VLM creation, got {err:?}"
        );
        let actor_count_after_first = vm.service::<Actors>().unwrap().borrow().list().len();
        assert_eq!(actor_count_after_first, 2, "only WorldInfo + 1 VLM actor may exist (no duplicate)");

        // Retrying after the latched mid-spawn failure must return the exact latched error and spawn 0 duplicates.
        let retry_err = vm.call(f_get_vlm, Some(g), vec![]).unwrap_err();
        assert_eq!(retry_err, err);
        assert_eq!(
            vm.service::<Actors>().unwrap().borrow().list().len(),
            actor_count_after_first,
            "retry after failed VLM spawn must not spawn a duplicate actor"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // (b) StepLimit inside VehicleLifetimeManager.PostBeginPlay after Actors insertion, followed by retry.
    {
        let (mut vm, dir, _wi, g, f_get_vlm, f_pbp) = vlm_callback_fixture();
        vm.register_native_for(f_pbp, Rc::new(|_c| Err(VmError::StepLimit)))
            .unwrap();

        let err = vm.call(f_get_vlm, Some(g), vec![]).unwrap_err();
        assert_eq!(err, VmError::StepLimit, "original StepLimit error must be preserved");
        let actor_count = vm.service::<Actors>().unwrap().borrow().list().len();
        assert_eq!(actor_count, 2, "only WorldInfo + 1 VLM actor should be in Actors");

        let retry = vm.call(f_get_vlm, Some(g), vec![]).unwrap_err();
        assert_eq!(retry, VmError::StepLimit, "retry must preserve original StepLimit error");
        assert_eq!(
            vm.service::<Actors>().unwrap().borrow().list().len(),
            actor_count,
            "retry after StepLimit must spawn zero duplicate managers"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // (c) Sol r2 finding 1: PostBeginPlay destroys an unrelated actor (so `Actors.len()` is unchanged!) and returns
    // StepLimit — the new VLM remains published in `Actors`, original StepLimit is preserved, and retry spawns 0 duplicates.
    {
        let (mut vm, dir, wi, g, f_get_vlm, f_pbp) = vlm_callback_fixture();
        let actor_cls = vm.find_class("Engine.Actor").unwrap();
        let vlm_cls = vm.find_class("WillowGame.VehicleLifetimeManager").unwrap();
        let bystander = ow_world::actors::spawn(&mut vm, wi, &ow_world::actors::SpawnRequest::new(Some(actor_cls)))
            .unwrap()
            .unwrap();
        set(&mut vm, bystander, "Role", Value::Byte(ow_world::actors::ROLE_AUTHORITY)).unwrap();
        let len_before = vm.service::<Actors>().unwrap().borrow().list().len();
        assert_eq!(len_before, 2, "WorldInfo + bystander before spawn");

        vm.register_native_for(
            f_pbp,
            Rc::new(move |c| {
                let destroyed = ow_world::actors::destroy(c.vm, bystander)?;
                assert!(destroyed, "bystander should be destroyed");
                Err(VmError::StepLimit)
            }),
        )
        .unwrap();

        let err = vm.call(f_get_vlm, Some(g), vec![]).unwrap_err();
        assert_eq!(err, VmError::StepLimit, "original StepLimit must be preserved");
        let list_after: Vec<ObjRef> = vm.service::<Actors>().unwrap().borrow().list().to_vec();
        assert_eq!(list_after.len(), len_before, "Actors.len() is unchanged because bystander was destroyed");
        let vlm_count = list_after
            .iter()
            .filter(|&&a| vm.space.heap.get(a).is_ok_and(|o| !o.destroyed && vm.space.classes.is_child_of(o.class, vlm_cls)))
            .count();
        assert_eq!(vlm_count, 1, "the newly spawned VLM must remain published in Actors");

        // Retry must return latched StepLimit and spawn ZERO duplicate VLMs even though Actors.len() was unchanged!
        let retry = vm.call(f_get_vlm, Some(g), vec![]).unwrap_err();
        assert_eq!(retry, VmError::StepLimit, "retry must preserve latched StepLimit");
        let vlm_count_after_retry = vm
            .service::<Actors>()
            .unwrap()
            .borrow()
            .list()
            .iter()
            .filter(|&&a| vm.space.heap.get(a).is_ok_and(|o| !o.destroyed && vm.space.classes.is_child_of(o.class, vlm_cls)))
            .count();
        assert_eq!(vlm_count_after_retry, 1, "retry must not spawn a duplicate VLM");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // (d) Sol r3 finding 1: PostBeginPlay destroys the actor being initialized for `g1`, spawns a manager for another
    // receiver `g2`, destroys an unrelated bystander, and returns `StepLimit`. Because `g1`'s exact published `ObjRef`
    // was destroyed (only `g2`'s manager remains live), `g1` MUST NOT be latched and a retry for `g1` succeeds!
    {
        let (mut vm, dir, wi, g1, f_get_vlm, f_pbp) = vlm_callback_fixture();
        let actor_cls = vm.find_class("Engine.Actor").unwrap();
        let globals_cls = vm.space.heap.get(g1).unwrap().class;
        let g2 = make(&mut vm, globals_cls, "Globals2");
        let bystander = ow_world::actors::spawn(&mut vm, wi, &ow_world::actors::SpawnRequest::new(Some(actor_cls)))
            .unwrap()
            .unwrap();
        set(&mut vm, bystander, "Role", Value::Byte(ow_world::actors::ROLE_AUTHORITY)).unwrap();

        let pbp_calls = Rc::new(std::cell::Cell::new(0u32));
        let pbp_calls_cb = pbp_calls.clone();
        vm.register_native_for(
            f_pbp,
            Rc::new(move |c| {
                let n = pbp_calls_cb.get();
                pbp_calls_cb.set(n + 1);
                if n == 0 {
                    let me_vlm = c.this.unwrap();
                    set(c.vm, me_vlm, "Role", Value::Byte(ow_world::actors::ROLE_AUTHORITY)).unwrap();
                    assert!(ow_world::actors::destroy(c.vm, me_vlm)?, "g1's in-flight VLM should be destroyed");
                    let vlm2_val = c.vm.call(f_get_vlm, Some(g2), vec![])?.ret;
                    assert!(matches!(vlm2_val, Value::Object(Some(_))), "g2 spawn should succeed");
                    assert!(ow_world::actors::destroy(c.vm, bystander)?, "bystander should be destroyed");
                    return Err(VmError::StepLimit);
                }
                Ok(Value::None)
            }),
        )
        .unwrap();

        let err = vm.call(f_get_vlm, Some(g1), vec![]).unwrap_err();
        assert_eq!(err, VmError::StepLimit, "g1's first call must return StepLimit");
        let g2_vlm = match get(&mut vm, g2, "TheVehicleLifetimeManager").unwrap() {
            Some(Value::Object(Some(v))) => v,
            other => panic!("expected g2 to have its own cached VLM, got {other:?}"),
        };

        // Retrying `g1` must NOT be latched against `g2`'s manager — it must succeed and publish `g1`'s own manager!
        let g1_retry = vm.call(f_get_vlm, Some(g1), vec![]).unwrap().ret;
        let g1_vlm = match g1_retry {
            Value::Object(Some(v)) => v,
            other => panic!("expected g1 retry to succeed with a new VLM, got {other:?}"),
        };
        assert_ne!(g1_vlm, g2_vlm, "g1 and g2 must hold distinct VehicleLifetimeManager instances");
        assert_eq!(get(&mut vm, g1, "TheVehicleLifetimeManager").unwrap(), Some(Value::Object(Some(g1_vlm))));
        assert_eq!(get(&mut vm, g1_vlm, "Initialized").unwrap(), Some(Value::Bool(true)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // (e) Sol r4 finding: PostBeginPlay sets `bDeleteMe = true` directly on the manager (leaving it in `Actors` with
    // heap `destroyed == false`) and then returns `StepLimit`. Because `ow_world::actors::is_destroyed` considers it
    // destroyed, `g1` MUST NOT be latched and a retry for `g1` succeeds!
    {
        let (mut vm, dir, _wi, g1, f_get_vlm, f_pbp) = vlm_callback_fixture();
        let pbp_calls = Rc::new(std::cell::Cell::new(0u32));
        let pbp_calls_cb = pbp_calls.clone();
        vm.register_native_for(
            f_pbp,
            Rc::new(move |c| {
                let n = pbp_calls_cb.get();
                pbp_calls_cb.set(n + 1);
                if n == 0 {
                    let me_vlm = c.this.unwrap();
                    set(c.vm, me_vlm, "bDeleteMe", Value::Bool(true)).unwrap();
                    return Err(VmError::StepLimit);
                }
                Ok(Value::None)
            }),
        )
        .unwrap();

        let err = vm.call(f_get_vlm, Some(g1), vec![]).unwrap_err();
        assert_eq!(err, VmError::StepLimit, "first call must preserve StepLimit");
        assert_eq!(get(&mut vm, g1, "TheVehicleLifetimeManager").unwrap(), Some(Value::Object(None)));

        let retry = vm.call(f_get_vlm, Some(g1), vec![]).unwrap().ret;
        let g1_vlm = match retry {
            Value::Object(Some(v)) => v,
            other => panic!("retry after bDeleteMe=true + StepLimit must succeed, got {other:?}"),
        };
        assert_eq!(get(&mut vm, g1, "TheVehicleLifetimeManager").unwrap(), Some(Value::Object(Some(g1_vlm))));
        assert_eq!(get(&mut vm, g1_vlm, "Initialized").unwrap(), Some(Value::Bool(true)));
        assert_eq!(get(&mut vm, g1_vlm, "bDeleteMe").unwrap(), Some(Value::Bool(false)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// PR #887 Sol r1 finding 5: `ParticleSystemComponent.DeactivateSystem` refuses write-free `NotRead` on cooked
/// `Origin::Export` / `Origin::Resource` components (or runtime components owned by a cooked non-Package/non-Level
/// archetype) whose `RF_ArchetypeObject` flags are not decoded, keeps CDO-owned cooked templates as exact no-ops, and
/// succeeds on live `Origin::Runtime` components (including under cooked `Engine.Level` / `Core.Package` outers).
#[test]
fn sol_r1_psc_deactivate_system_refuses_cooked_archetype_and_allows_live_runtime() {
    let mut x = fx(ParityMode::Off);
    enable_headless_presentation(&mut x.vm).unwrap();
    let wi = make(&mut x.vm, x.world_info, "WI");
    set(&mut x.vm, wi, "TimeSeconds", Value::Float(42.0)).unwrap();
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    x.vm.add_service(actors).unwrap();

    let level_cls = def_class(&mut x.vm, "Engine.Level", Some(x.object), &[]);
    let pkg = x
        .vm
        .space
        .alloc(x.package_cls, "Sanctuary_P", None, Origin::Export { package: 0, index: 1 })
        .unwrap();
    let level = x
        .vm
        .space
        .alloc(level_cls, "PersistentLevel", Some(pkg), Origin::Export { package: 0, index: 2 })
        .unwrap();

    // (a) Resident cooked archetype outside any CDO chain -> write-free NotRead (0 writes, 0 logs).
    let cooked_arch = x
        .vm
        .space
        .alloc(x.psc, "PSC_Archetype", Some(pkg), Origin::Export { package: 0, index: 10 })
        .unwrap();
    let before = counters(&x.vm);
    let logs_before = x.vm.log.len();
    let err = x.vm.call(x.f_deactivate_sys, Some(cooked_arch), vec![]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("archetype")),
        "expected NotRead on cooked archetype PSC, got {err:?}"
    );
    assert_eq!(counters(&x.vm), before);
    assert_eq!(x.vm.log.len(), logs_before);
    assert_eq!(get(&mut x.vm, cooked_arch, "bWasDeactivated").unwrap(), Some(Value::Bool(false)));

    // (b) Runtime PSC owned by a cooked non-Package/non-Level actor archetype -> write-free NotRead.
    let cooked_actor_arch = x
        .vm
        .space
        .alloc(x.actor, "Actor_Archetype", Some(pkg), Origin::Export { package: 0, index: 11 })
        .unwrap();
    let child_of_arch = x
        .vm
        .space
        .alloc(x.psc, "PSC_InArch", Some(cooked_actor_arch), Origin::Runtime)
        .unwrap();
    let before = counters(&x.vm);
    let err = x.vm.call(x.f_deactivate_sys, Some(child_of_arch), vec![]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("archetype")),
        "expected NotRead on PSC owned by cooked archetype, got {err:?}"
    );
    assert_eq!(counters(&x.vm), before);

    // (c) Cooked subobject inside a Default__ CDO outer -> exact template no-op (Ok, 0 writes, 0 logs).
    let cdo_actor = x
        .vm
        .space
        .alloc(x.actor, "Default__Actor", Some(pkg), Origin::Default { class: x.actor })
        .unwrap();
    let cooked_cdo_sub = x
        .vm
        .space
        .alloc(x.psc, "PSC_TemplateSub", Some(cdo_actor), Origin::Export { package: 0, index: 12 })
        .unwrap();
    let before = counters(&x.vm);
    let logs_before = x.vm.log.len();
    x.vm.call(x.f_deactivate_sys, Some(cooked_cdo_sub), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(x.vm.log.len(), logs_before);

    // (d) Live Origin::Runtime PSC owned by a runtime actor under cooked Engine.Level -> Core.Package succeeds!
    let live_actor = x
        .vm
        .space
        .alloc(x.actor, "LiveActor_0", Some(level), Origin::Runtime)
        .unwrap();
    let live_psc = x
        .vm
        .space
        .alloc(x.psc, "LivePSC_0", Some(live_actor), Origin::Runtime)
        .unwrap();
    x.vm.call(x.f_deactivate_sys, Some(live_psc), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, live_psc, "bSuppressSpawning").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, live_psc, "bWasDeactivated").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, live_psc, "LastRenderTime").unwrap(), Some(Value::Float(42.0)));
}

/// PR #887 Sol r1 finding 6: `WillowEffectCoordinator.PushEffect` / `PopEffect` proxy preflight requires a proven
/// negative on package-backed targets — refusing write-free `NotRead` whenever `ICoordinatedEffectTargetProxy` is
/// absent from packages, an interface entry is unresolved, an interface target resolved to missing (`Some(None)`), or
/// a package-backed target's class has no `CodeIndex` entry; succeeding once the class & interface bodies are decoded
/// and every interface entry resolves cleanly to a non-proxy.
#[test]
fn sol_r1_effect_coordinator_proxy_interface_proven_negative() {
    use ow_core::PackageName;
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::{Export, ints};

    const INTERFACE: u32 = 2 | 0x4000;

    fn real_class(t: &mut ScriptToy, name: &str, super_ref: i32, within: i32, flags: u32, table: &[i32]) -> i32 {
        let at = t.p.next_export();
        let spec = ClassBodySpec {
            flags,
            interfaces: table.iter().map(|&c| (c, 0)).collect(),
            ..ClassBodySpec::new(super_ref, within, at + 1)
        };
        let body = class_body(&mut t.p, &spec);
        let mut export = Export::new(0, name, body);
        export.super_ = super_ref;
        assert_eq!(t.p.add_export_with(export), at);
        let mut default = ints(&[0]);
        default.extend_from_slice(&t.none);
        t.p.add_export_with(Export::new(at, &format!("Default__{name}"), default));
        at
    }

    fn setup_coord(vm: &mut Vm, object: ClassId) -> (ObjRef, ObjRef, FuncId, FuncId) {
        let obj_k = PropKind::Object { class: object };
        let proc_sid = def_struct(
            vm,
            "WillowGame.WillowEffectCoordinator.CoordinatedEffectProcess",
            &[("Target", obj_k.clone(), 1)],
        );
        let coord_cls = def_class(
            vm,
            "WillowGame.WillowEffectCoordinator",
            Some(object),
            &[
                ("Processes", PropKind::Array(Box::new(PropKind::Struct(proc_sid))), 1),
                ("SupportedEffects", PropKind::Array(Box::new(obj_k.clone())), 1),
            ],
        );
        let edef_cls = def_class(
            vm,
            "WillowGame.CoordinatedEffectDefinition",
            Some(object),
            &[("EffectDuration", PropKind::Float, 1)],
        );
        let f_push = def_native(
            vm,
            EFFECT_COORDINATOR_PUSH,
            coord_cls,
            &[
                ("Target", obj_k.clone(), false),
                ("TheDefinition", obj_k.clone(), false),
                ("EffectOwner", obj_k.clone(), false),
                ("StartingPercent", PropKind::Float, true),
                ("IgnoreInstanceData", PropKind::Name, true),
                ("bViaReplication", PropKind::Bool, true),
                ("EffectCompleteDelegate", PropKind::Delegate, true),
            ],
            Some(PropKind::Float),
        );
        let f_pop = def_native(
            vm,
            EFFECT_COORDINATOR_POP,
            coord_cls,
            &[
                ("Target", obj_k.clone(), false),
                ("TheDefinition", obj_k.clone(), false),
                ("EffectOwner", obj_k, false),
                ("IncludeChainedEffects", PropKind::Bool, true),
            ],
            Some(PropKind::Bool),
        );
        vm.register_native_for(f_push, Rc::new(effect_coordinator_push)).unwrap();
        vm.register_native_for(f_pop, Rc::new(effect_coordinator_pop)).unwrap();
        let coord = make(vm, coord_cls, "Coord");
        let edef = make(vm, edef_cls, "EDef");
        set(vm, edef, "EffectDuration", Value::Float(2.0)).unwrap();
        (coord, edef, f_push, f_pop)
    }

    // 1. Package WITHOUT ICoordinatedEffectTargetProxy -> package-backed target refuses write-free NotRead.
    {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-l14-proxy-missing-iface-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let bytes = {
            let mut t = ScriptToy::with_imports(&["Class"]);
            let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
            let _pawn = real_class(&mut t, "WillowPlayerPawn", object, object, 2, &[]);
            t.build()
        };
        let defs = DefStore::from_synthetic(
            &dir,
            &[("WillowGame.upk", bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        vm.defs.code_mut().1.load(&PackageName::parse("WillowGame").unwrap()).unwrap();
        let object = vm.find_class("WillowGame.Object").unwrap();
        let pawn_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
        let (coord, edef, f_push, f_pop) = setup_coord(&mut vm, object);
        enable_headless_presentation(&mut vm).unwrap();
        let target = make(&mut vm, pawn_cls, "PawnNoIface");

        let before = counters(&vm);
        let err_push = vm
            .call(f_push, Some(coord), vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(None)])
            .unwrap_err();
        let err_pop = vm
            .call(f_pop, Some(coord), vec![Value::Object(Some(target)), Value::Object(Some(edef)), Value::Object(None)])
            .unwrap_err();
        assert!(matches!(err_push, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_push:?}");
        assert!(matches!(err_pop, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_pop:?}");
        assert_eq!(counters(&vm), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // 2. Package WITH decoded ICoordinatedEffectTargetProxy + decoded classes:
    //    - CleanPawn (no interfaces): proven negative -> succeeds (even as an unloaded Origin::Resource stand-in!).
    //    - OtherIfacePawn (implements IOther): unresolved -> NotRead; resolved -> proven negative -> succeeds!
    //    - BrokenIfacePawn (implements missing import IAbsent): resolved to Some(None) -> interface_target_missing -> NotRead!
    //    - Subclass of package CleanPawn with no CodeIndex key -> NotRead!
    //    - Pure synthetic class with Origin::Export -> NotRead!
    {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-l14-proxy-proven-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let bytes = {
            let mut t = ScriptToy::with_imports(&["Class"]);
            let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
            let _iproxy = real_class(&mut t, "ICoordinatedEffectTargetProxy", object, object, INTERFACE, &[]);
            let iother = real_class(&mut t, "IOtherInterface", object, object, INTERFACE, &[]);
            let missing_pkg = t.p.add_import("Core", "Package", 0, "NoSuchPkg");
            let missing_iface = t.p.add_import("Core", "Class", missing_pkg, "IAbsentInterface");
            let missing_super = t.p.add_import("Core", "Class", missing_pkg, "IMissingBaseInterface");
            let iderived = real_class(&mut t, "IDerivedInterface", missing_super, object, INTERFACE, &[]);
            let _clean = real_class(&mut t, "CleanPawn", object, object, 2, &[]);
            let _other = real_class(&mut t, "OtherIfacePawn", object, object, 2, &[iother]);
            let _broken = real_class(&mut t, "BrokenIfacePawn", object, object, 2, &[missing_iface]);
            let _derived_if = real_class(&mut t, "DerivedIfacePawn", object, object, 2, &[iderived]);
            t.build()
        };
        let defs = DefStore::from_synthetic(
            &dir,
            &[("WillowGame.upk", bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        vm.defs.code_mut().1.load(&PackageName::parse("WillowGame").unwrap()).unwrap();
        let object = vm.find_class("WillowGame.Object").unwrap();
        let _iproxy = vm.find_class(COORDINATOR_TARGET_PROXY_INTERFACE).unwrap();
        let clean_cls = vm.find_class("WillowGame.CleanPawn").unwrap();
        let other_cls = vm.find_class("WillowGame.OtherIfacePawn").unwrap();
        let broken_cls = vm.find_class("WillowGame.BrokenIfacePawn").unwrap();
        let derived_if_cls = vm.find_class("WillowGame.DerivedIfacePawn").unwrap();
        let (coord, edef, f_push, f_pop) = setup_coord(&mut vm, object);
        enable_headless_presentation(&mut vm).unwrap();

        // (a) CleanPawn (even unloaded Origin::Resource stand-in) -> proven negative -> PushEffect returns 2.0!
        let clean_target = vm
            .space
            .alloc_stand_in(clean_cls, "CleanStandIn", Origin::Resource { package: 0, index: -1 })
            .unwrap();
        let loads_before = vm.defs.load_transitions();
        assert_eq!(
            vm.call(f_push, Some(coord), vec![Value::Object(Some(clean_target)), Value::Object(Some(edef)), Value::Object(None)])
                .unwrap()
                .ret,
            Value::Float(2.0)
        );
        assert_eq!(vm.defs.load_transitions(), loads_before, "PushEffect must stay load-free");

        // (b) OtherIfacePawn BEFORE resolve_interface_tables -> unresolved -> NotRead; AFTER -> proven negative -> succeeds!
        let other_target = make(&mut vm, other_cls, "OtherTarget");
        let before = counters(&vm);
        let err = vm
            .call(f_push, Some(coord), vec![Value::Object(Some(other_target)), Value::Object(Some(edef)), Value::Object(None)])
            .unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("unresolved")),
            "expected NotRead on unresolved interface chain, got {err:?}"
        );
        assert_eq!(counters(&vm), before);
        let resolved = vm.resolve_interface_tables(other_cls);
        assert_eq!(resolved, 1);
        assert_eq!(
            vm.call(f_push, Some(coord), vec![Value::Object(Some(other_target)), Value::Object(Some(edef)), Value::Object(None)])
                .unwrap()
                .ret,
            Value::Float(2.0)
        );

        // (c) BrokenIfacePawn AFTER resolve_interface_tables -> target cached as Some(None) -> interface_target_missing -> NotRead!
        let broken_target = make(&mut vm, broken_cls, "BrokenTarget");
        let _ = vm.resolve_interface_tables(broken_cls);
        let before = counters(&vm);
        let err_push = vm
            .call(f_push, Some(coord), vec![Value::Object(Some(broken_target)), Value::Object(Some(edef)), Value::Object(None)])
            .unwrap_err();
        let err_pop = vm
            .call(f_pop, Some(coord), vec![Value::Object(Some(broken_target)), Value::Object(Some(edef)), Value::Object(None)])
            .unwrap_err();
        assert!(
            matches!(err_push, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("interface target missing")),
            "expected NotRead on interface_target_missing in PushEffect, got {err_push:?}"
        );
        assert!(
            matches!(err_pop, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("interface target missing")),
            "expected NotRead on interface_target_missing in PopEffect, got {err_pop:?}"
        );
        assert_eq!(counters(&vm), before);

        // (d) Subclass of package CleanPawn with no CodeIndex key -> NotRead (0 writes).
        let unindexed_sub = def_class(&mut vm, "Toy.UnindexedSub", Some(clean_cls), &[]);
        let sub_target = make(&mut vm, unindexed_sub, "SubTarget");
        let before = counters(&vm);
        let err = vm
            .call(f_push, Some(coord), vec![Value::Object(Some(sub_target)), Value::Object(Some(edef)), Value::Object(None)])
            .unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("CodeIndex")),
            "expected NotRead on unindexed package subclass, got {err:?}"
        );
        assert_eq!(counters(&vm), before);

        // (e) Origin::Export object of a class without CodeIndex key -> NotRead (0 writes).
        let detached_cls = def_class(&mut vm, "Toy.DetachedExport", None, &[]);
        let export_target = vm
            .space
            .alloc(detached_cls, "CookedDetached", None, Origin::Export { package: 0, index: 99 })
            .unwrap();
        let before = counters(&vm);
        let err = vm
            .call(f_push, Some(coord), vec![Value::Object(Some(export_target)), Value::Object(Some(edef)), Value::Object(None)])
            .unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("CodeIndex")),
            "expected NotRead on Origin::Export without CodeIndex key, got {err:?}"
        );
        assert_eq!(counters(&vm), before);

        // (f) Sol r2 finding 3: DerivedIfacePawn implements IDerivedInterface whose superclass import is missing ->
        // interface entry itself resolves to Some(Some(IDerivedInterface)), so `interface_target_missing` is None,
        // yet `resolved_interface_ancestry_incomplete` catches the truncated superclass chain -> write-free NotRead!
        let derived_target = make(&mut vm, derived_if_cls, "DerivedIfaceTarget");
        let resolved = vm.resolve_interface_tables(derived_if_cls);
        assert_eq!(resolved, 1);
        {
            let code = vm.defs.code();
            let ck = code.key_of(derived_if_cls).unwrap();
            assert!(code.interface_target_missing(ck).is_none());
            assert!(code.resolved_interface_ancestry_incomplete(ck).is_some());
        }
        let before = counters(&vm);
        let err_push = vm
            .call(
                f_push,
                Some(coord),
                vec![Value::Object(Some(derived_target)), Value::Object(Some(edef)), Value::Object(None)],
            )
            .unwrap_err();
        let err_pop = vm
            .call(
                f_pop,
                Some(coord),
                vec![Value::Object(Some(derived_target)), Value::Object(Some(edef)), Value::Object(None)],
            )
            .unwrap_err();
        assert!(
            matches!(err_push, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("incomplete superclass ancestry")),
            "expected NotRead on incomplete interface superclass ancestry in PushEffect, got {err_push:?}"
        );
        assert!(
            matches!(err_pop, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("incomplete superclass ancestry")),
            "expected NotRead on incomplete interface superclass ancestry in PopEffect, got {err_pop:?}"
        );
        assert_eq!(counters(&vm), before);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
