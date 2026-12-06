//! Synthetic unit tests for `crates/ow-combat/src/l13_injured_tail.rs` (AGENTS.md rule 9: invented fixtures only).
//! Covers `NATIVE_L13_INJURED_TAIL.md` §7 items 1–9, Hub rulings R1/R2/R3, Sol r1 & r2 refinements (equal-value
//! malformed-declaration check on `SetOwnerNoSee`, ordinary & unloaded owners on `SetAbsolute`, two-output
//! `EventOutput` routing + write-free payload preflight on `OnPlayerEvent`, late multi-component refusal atomicity,
//! load-free `Part_DownState_Screen` classification), cross-crate wiring, and `ParityMode::Reference` invariance.
//! AI-assisted (Antigravity).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_behavior::kernel::natives as kernel_natives;
use ow_behavior::registry::Handler;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_inventory::attach_mesh::particle_activation::{ParticleEngineFlags, add_particle_engine_flags};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::Export;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{CPF_OPT, CPF_OUT, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativePack, StubPolicy, Vm, WorldTimeQuery};
use ow_vm::error::VmError;

use super::*;
use crate::bleed_natives::enable_headless_presentation;

const NATIVE: u32 = 0x400 | 0x20000;
static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ow-combat-l13-tail-{tag}-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn toy_enum(t: &mut ScriptToy, owner: i32, name: &str, values: &[&str]) -> i32 {
    let enum_cls = t.p.add_import("Core", "Class", 0, "Enum");
    let mut payload = Vec::new();
    payload.extend_from_slice(&0i32.to_le_bytes()); // net index
    payload.extend_from_slice(&t.p.fname("None", 0)); // next = None
    payload.extend_from_slice(&0i32.to_le_bytes()); // super
    payload.extend_from_slice(&i32::try_from(values.len()).unwrap().to_le_bytes());
    for v in values {
        payload.extend_from_slice(&t.p.fname(v, 0));
    }
    let mut exp = Export::new(enum_cls, name, payload);
    exp.outer = owner;
    t.p.add_export_with(exp)
}

fn obj_prop_payload(t: &mut ScriptToy, prop_name: &str, target_export: i32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0i32.to_le_bytes()); // net index
    out.extend_from_slice(&t.p.fname(prop_name, 0));
    out.extend_from_slice(&t.p.fname("ObjectProperty", 0));
    out.extend_from_slice(&4i32.to_le_bytes()); // size = 4
    out.extend_from_slice(&0i32.to_le_bytes()); // array index = 0
    out.extend_from_slice(&target_export.to_le_bytes());
    out.extend_from_slice(&t.p.fname("None", 0));
    out
}

fn cold_export(t: &mut ScriptToy, class_idx: i32, name: &str) -> i32 {
    let mut payload = Vec::new();
    payload.extend_from_slice(&0i32.to_le_bytes());
    payload.extend_from_slice(&t.p.fname("None", 0));
    let exp = Export::new(class_idx, name, payload);
    t.p.add_export_with(exp)
}

fn native_fn(t: &mut ScriptToy, owner: i32, name: &str, params: &[(&str, &str, u64, i32)], ret: Option<(&str, i32)>) {
    let ps: Vec<Param> = params
        .iter()
        .map(|&(k, n, flags, tr)| Param { flags, type_ref: tr, ..Param::new(k, n) })
        .collect();
    t.function(owner, name, &ps, ret, &[], &FunctionSpec::new(NATIVE, name), |_| None);
}

fn build_engine_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Byte", "Name", "Struct", "Array", "Class"]);
    let object = t.class("Object", 0);
    let actor = t.class("Actor", object);
    t.prop("Bool", actor, "bStatic", 0, 0);
    t.prop("Bool", actor, "bTickIsDisabled", 0, 0);
    t.prop("Bool", actor, "bDeleteMe", 0, 0);
    toy_array_of(&mut t, actor, "Components", "Object", object);
    t.prop("Object", actor, "WorldInfo", 0, object);

    let world_info = t.class("WorldInfo", actor);
    t.prop("Float", world_info, "TimeSeconds", 0, 0);
    let hud = t.class("HUD", actor);
    let controller = t.class("PlayerController", actor);
    t.prop("Object", controller, "myHUD", 0, hud);
    let pawn = t.class("Pawn", actor);

    let pointer = toy_struct(&mut t, object, "Pointer", None);
    t.prop("Int", pointer, "Dummy", 0, 0);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }

    let ak_event = t.class("AkEvent", object);
    let ak_comp = t.class("AkComponent", object);
    let mat_iface = t.class("MaterialInterface", object);
    let _mat_sub = t.class("MaterialInstanceConstant", mat_iface);
    let _non_mat = t.class("Texture2D", object);

    // ActorComponent / PrimitiveComponent / MalformedPrimitiveComponent / MeshComponent / ParticleSystemComponent
    let actor_comp = t.class("ActorComponent", object);
    t.prop("Byte", actor_comp, "TickGroup", 0, 0);
    t.prop("Object", actor_comp, "Owner", 0, actor);
    t.prop("Bool", actor_comp, "bAttached", 0, 0);
    t.prop("Bool", actor_comp, "bNeedsReattach", 0, 0);
    t.prop("Bool", actor_comp, "bNeedsUpdateTransform", 0, 0);
    t.prop("Struct", actor_comp, "Scene", 0, pointer);
    native_fn(&mut t, actor_comp, "SetTickGroup", &[("Byte", "NewTickGroup", 0, 0)], None);

    let prim_comp = t.class("PrimitiveComponent", actor_comp);
    t.prop("Bool", prim_comp, "bOwnerNoSee", 0, 0);
    t.prop("Bool", prim_comp, "bOnlyOwnerSee", 0, 0);
    t.prop("Bool", prim_comp, "bIgnoreOwnerHidden", 0, 0);
    t.prop("Byte", prim_comp, "DepthPriorityGroup", 0, 0);
    t.prop("Bool", prim_comp, "bInWorldForeground", 0, 0);
    t.prop("Bool", prim_comp, "AbsoluteTranslation", 0, 0);
    t.prop("Bool", prim_comp, "AbsoluteRotation", 0, 0);
    t.prop("Bool", prim_comp, "AbsoluteScale", 0, 0);
    t.prop("Bool", prim_comp, "HiddenGame", 0, 0);
    t.prop("Bool", prim_comp, "bAcceptsLights", 0, 0);
    t.prop("Byte", prim_comp, "DetailMode", 0, 0);
    t.prop("Float", prim_comp, "LastRenderTime", 0, 0);
    t.prop("Struct", prim_comp, "Rotation", 0, rotator);
    native_fn(&mut t, prim_comp, "SetOwnerNoSee", &[("Bool", "bNewOwnerNoSee", 0, 0)], None);
    native_fn(
        &mut t,
        prim_comp,
        "SetAbsolute",
        &[
            ("Bool", "NewAbsoluteTranslation", CPF_OPT, 0),
            ("Bool", "NewAbsoluteRotation", CPF_OPT, 0),
            ("Bool", "NewAbsoluteScale", CPF_OPT, 0),
        ],
        None,
    );
    native_fn(&mut t, prim_comp, "SetOnlyOwnerSee", &[("Bool", "bNewOnlyOwnerSee", 0, 0)], None);
    native_fn(&mut t, prim_comp, "SetIgnoreOwnerHidden", &[("Bool", "bNewIgnoreOwnerHidden", 0, 0)], None);
    native_fn(&mut t, prim_comp, "SetDepthPriorityGroup", &[("Byte", "NewDepthPriorityGroup", 0, 0)], None);
    native_fn(&mut t, prim_comp, "SetInWorldForeground", &[("Bool", "NewInWorldForegroundState", 0, 0)], None);

    // Subclass of PrimitiveComponent that shadows `Scene` with a malformed Int property (for equal-value schema test).
    let bad_prim = t.class("BadScenePrimitiveComponent", prim_comp);
    t.prop("Int", bad_prim, "Scene", 0, 0);

    // AnimNode & MeshComponent
    let anim_node = t.class("AnimNode", object);
    t.prop("Name", anim_node, "NodeName", 0, 0);
    let _anim_tree = t.class("AnimTree", anim_node);
    let skel_comp = t.class("MeshComponent", prim_comp);
    t.prop("Object", anim_node, "SkelComponent", 0, skel_comp);
    t.prop("Object", skel_comp, "Animations", 0, anim_node);
    toy_array_of(&mut t, skel_comp, "AnimTickArray", "Object", anim_node);
    t.prop("Object", pawn, "Mesh", 0, skel_comp);

    // ParticleSystem & ParticleSystemComponent
    let lod_setting = toy_struct(&mut t, object, "ParticleSystemLOD", None);
    t.prop("Bool", lod_setting, "bLit", 0, 0);
    let psys = t.class("ParticleSystem", object);
    t.prop("Object", psys, "PhysxParticleSystemRef", 0, psys);
    t.prop("Bool", psys, "bLoadIfPhysXLevel0", 0, 0);
    t.prop("Bool", psys, "bLoadIfPhysXLevel1", 0, 0);
    t.prop("Bool", psys, "bLoadIfPhysXLevel2", 0, 0);
    t.prop("Bool", psys, "bUseDelayRange", 0, 0);
    t.prop("Bool", psys, "bSkipSpawnCountCheck", 0, 0);
    t.prop("Float", psys, "Delay", 0, 0);
    t.prop("Float", psys, "DelayLow", 0, 0);
    t.prop("Float", psys, "fAudioDelaySeconds", 0, 0);
    t.prop("Float", psys, "WarmupTime", 0, 0);
    t.prop("Byte", psys, "LODMethod", 0, 0);
    toy_array_of(&mut t, psys, "LODDistances", "Float", 0);
    toy_array_of(&mut t, psys, "LODSettings", "Struct", lod_setting);
    toy_array_of(&mut t, psys, "Emitters", "Object", object);
    t.prop("Object", psys, "StartAudioEvent", 0, ak_event);
    t.prop("Object", psys, "StopAudioEvent", 0, ak_event);
    t.prop("Object", psys, "StartLoopingAudioEvent", 0, ak_event);
    t.prop("Object", psys, "StopLoopingAudioEvent", 0, ak_event);

    let psc = t.class("ParticleSystemComponent", prim_comp);
    let pspt_enum = toy_enum(
        &mut t,
        psc,
        "EParticleSysParamType",
        &[
            "PSPT_None",
            "PSPT_Scalar",
            "PSPT_ScalarRand",
            "PSPT_Vector",
            "PSPT_VectorRand",
            "PSPT_Color",
            "PSPT_Actor",
            "PSPT_Material",
        ],
    );
    let ps_param = toy_struct(&mut t, psc, "ParticleSysParam", None);
    t.prop("Name", ps_param, "Name", 0, 0);
    t.prop("Byte", ps_param, "ParamType", 0, pspt_enum);
    t.prop("Float", ps_param, "Scalar", 0, 0);
    t.prop("Object", ps_param, "Material", 0, mat_iface);
    toy_array_of(&mut t, psc, "InstanceParameters", "Struct", ps_param);
    t.prop("Object", psc, "Template", 0, psys);
    t.prop("Bool", psc, "bIsViewRelevanceDirty", 0, 0);
    t.prop("Bool", psc, "bAutoActivate", 0, 0);
    t.prop("Bool", psc, "bIsActive", 0, 0);
    t.prop("Bool", psc, "bWasDeactivated", 0, 0);
    t.prop("Bool", psc, "bJustAttached", 0, 0);
    t.prop("Bool", psc, "bWasCompleted", 0, 0);
    t.prop("Bool", psc, "bSuppressSpawning", 0, 0);
    t.prop("Bool", psc, "bHasBeenActivated", 0, 0);
    t.prop("Bool", psc, "bLODUpdatePending", 0, 0);
    t.prop("Bool", psc, "bOverrideLODMethod", 0, 0);
    t.prop("Bool", psc, "bWarmingUp", 0, 0);
    t.prop("Bool", psc, "bSkipUpdateDynamicDataDuringTick", 0, 0);
    t.prop("Bool", psc, "bRecacheViewRelevance", 0, 0);
    t.prop("Bool", psc, "bSkipSpawnCountCheck", 0, 0);
    t.prop("Bool", psc, "AudioEnabled", 0, 0);
    t.prop("Bool", psc, "bStartEventPlayed", 0, 0);
    t.prop("Float", psc, "EmitterDelay", 0, 0);
    t.prop("Float", psc, "AudioEventDelay", 0, 0);
    t.prop("Float", psc, "AccumTickTime", 0, 0);
    t.prop("Float", psc, "WarmupTime", 0, 0);
    t.prop("Int", psc, "LODLevel", 0, 0);
    t.prop("Byte", psc, "LODMethod", 0, 0);
    let looping_info = toy_struct(&mut t, psc, "AkLoopingInfo", None);
    t.prop("Object", looping_info, "SourceComponent", 0, ak_comp);
    t.prop("Int", looping_info, "AkPlayingId", 0, 0);
    t.prop("Struct", psc, "LoopingAkPlayingInfo", 0, looping_info);
    toy_array_of(&mut t, psc, "EmitterInstances", "Struct", pointer);
    toy_array_of(&mut t, psc, "SMComponents", "Object", object);
    toy_array_of(&mut t, psc, "SMMaterialInterfaces", "Object", object);

    native_fn(
        &mut t,
        psc,
        "SetMaterialParameter",
        &[("Name", "ParameterName", 0, 0), ("Object", "Param", 0, mat_iface)],
        None,
    );
    native_fn(
        &mut t,
        psc,
        "SetFloatParameter",
        &[("Name", "ParameterName", 0, 0), ("Float", "Param", 0, 0)],
        None,
    );
    native_fn(&mut t, psc, "SetTemplate", &[("Object", "NewTemplate", 0, psys)], None);
    native_fn(&mut t, psc, "ActivateSystem", &[("Bool", "bFlagAsJustAttached", CPF_OPT, 0)], None);

    // Cold unloaded exports + a holder object that references them lazily without loading them.
    let holder_cls = t.class("ColdHolder", object);
    t.prop("Object", holder_cls, "Target", 0, object);
    let cold_down = cold_export(&mut t, psys, "Part_DownState_Screen");
    let cold_actor = cold_export(&mut t, actor, "ColdOwnerActor");
    let holder_down_payload = obj_prop_payload(&mut t, "Target", cold_down);
    t.p.add_export_with(Export::new(holder_cls, "HoldDownState", holder_down_payload));
    let holder_owner_payload = obj_prop_payload(&mut t, "Target", cold_actor);
    t.p.add_export_with(Export::new(holder_cls, "HoldColdOwner", holder_owner_payload));

    t.build()
}

fn build_gearbox_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Byte", "Name", "Struct", "Array"]);
    let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", eng_pkg, "Object");
    let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");

    let handle = toy_struct(&mut t, 0, "BehaviorConsumerHandle", None);
    t.prop("Int", handle, "PID", 0, 0);

    // BehaviorProviderDefinition with real `provider::decode` schema (EventData2, BehaviorData2, Consolidated*Data)
    let bpd = t.class("BehaviorProviderDefinition", object);
    let bvar_enum = toy_enum(
        &mut t,
        bpd,
        "EBehaviorVariableType",
        &[
            "BVAR_None",
            "BVAR_Bool",
            "BVAR_Int",
            "BVAR_Float",
            "BVAR_Vector",
            "BVAR_Object",
            "BVAR_NamedKismetVariable",
        ],
    );
    let bvl_enum = toy_enum(
        &mut t,
        bpd,
        "EBehaviorVariableLinkType",
        &["BVARLINK_Unknown", "BVARLINK_Context", "BVARLINK_Input", "BVARLINK_Output"],
    );
    let packed = toy_struct(&mut t, bpd, "BehaviorPackedRange", None);
    t.prop("Int", packed, "ArrayIndexAndLength", 0, 0);

    let bvar = toy_struct(&mut t, bpd, "BehaviorVariableData", None);
    t.prop("Name", bvar, "Name", 0, 0);
    t.prop("Byte", bvar, "Type", 0, bvar_enum);

    let out_link = toy_struct(&mut t, bpd, "BehaviorOutputLinkData", None);
    t.prop("Int", out_link, "LinkIdAndLinkedBehavior", 0, 0);
    t.prop("Float", out_link, "ActivateDelay", 0, 0);

    let vlink = toy_struct(&mut t, bpd, "BehaviorVariableLinkData", None);
    t.prop("Name", vlink, "PropertyName", 0, 0);
    t.prop("Byte", vlink, "VariableLinkType", 0, bvl_enum);
    t.prop("Int", vlink, "ConnectionIndex", 0, 0);
    t.prop("Struct", vlink, "LinkedVariables", 0, packed);

    let ev_user = toy_struct(&mut t, bpd, "BehaviorEventUserData", None);
    t.prop("Name", ev_user, "EventName", 0, 0);
    t.prop("Bool", ev_user, "bEnabled", 0, 0);
    t.prop("Int", ev_user, "MaxTriggerCount", 0, 0);
    t.prop("Float", ev_user, "ReTriggerDelay", 0, 0);

    let ev2 = toy_struct(&mut t, bpd, "BehaviorEventData2", None);
    t.prop("Struct", ev2, "UserData", 0, ev_user);
    t.prop("Struct", ev2, "OutputLinks", 0, packed);
    t.prop("Struct", ev2, "OutputVariables", 0, packed);

    let beh2 = toy_struct(&mut t, bpd, "BehaviorData2", None);
    t.prop("Object", beh2, "Behavior", 0, object);
    t.prop("Struct", beh2, "OutputLinks", 0, packed);
    t.prop("Struct", beh2, "LinkedVariables", 0, packed);

    let seq = toy_struct(&mut t, bpd, "BehaviorSequenceData", None);
    t.prop("Name", seq, "BehaviorSequenceName", 0, 0);
    t.prop("Bool", seq, "bEnabledOnSpawn", 0, 0);
    toy_array_of(&mut t, seq, "VariableData", "Struct", bvar);
    toy_array_of(&mut t, seq, "ConsolidatedOutputLinkData", "Struct", out_link);
    toy_array_of(&mut t, seq, "ConsolidatedVariableLinkData", "Struct", vlink);
    toy_array_of(&mut t, seq, "ConsolidatedLinkedVariables", "Int", 0);
    toy_array_of(&mut t, seq, "EventData2", "Struct", ev2);
    toy_array_of(&mut t, seq, "BehaviorData2", "Struct", beh2);
    toy_array_of(&mut t, bpd, "BehaviorSequences", "Struct", seq);

    let beh_a = t.class("Behavior_ToyOut19", object);
    let beh_b = t.class("Behavior_ToyOut20", object);
    let _beh19_exp = cold_export(&mut t, beh_a, "Beh19Def");
    let _beh20_exp = cold_export(&mut t, beh_b, "Beh20Def");
    let _good_bpd_exp = cold_export(&mut t, bpd, "GoodBpdDef");
    let _bad_bpd_exp = cold_export(&mut t, bpd, "BadBpdDef");
    let _split_bpd_exp = cold_export(&mut t, bpd, "SplitBpdDef");

    let bk = t.class("BehaviorKernel", object);
    native_fn(
        &mut t,
        bk,
        "RegisterBehaviorConsumer",
        &[("Object", "Consumer", 0, object)],
        Some(("Struct", handle)),
    );
    native_fn(
        &mut t,
        bk,
        "IntializeBehaviorProviderForConsumer",
        &[("Struct", "ConsumerHandle", CPF_OUT, handle), ("Object", "ProviderDefinition", 0, bpd)],
        None,
    );

    // AIComponent & MindTargetInfo
    let mti = t.class("MindTargetInfo", object);
    t.prop("Object", mti, "Target", 0, actor);
    let ai_comp = t.class("AIComponent", object);
    t.prop("Object", ai_comp, "CurrentTarget", 0, actor);
    toy_array_of(&mut t, ai_comp, "Targets", "Object", mti);
    native_fn(&mut t, ai_comp, "ForceRemoveTarget", &[("Object", "Target", 0, actor)], None);

    t.build()
}

fn build_willow_pkg() -> Vec<u8> {
    let mut t = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Byte", "Name", "Struct", "Array"]);
    let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", eng_pkg, "Object");
    let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
    let hud = t.p.add_import("Core", "Class", eng_pkg, "HUD");
    let pc = t.p.add_import("Core", "Class", eng_pkg, "PlayerController");
    let pawn = t.p.add_import("Core", "Class", eng_pkg, "Pawn");
    let anim_node = t.p.add_import("Core", "Class", eng_pkg, "AnimNode");

    let willow_hud = t.class("WillowHUD", hud);
    let movie = t.class("WillowHUDGFxMovie", object);
    t.prop("Object", willow_hud, "HUDMovie", 0, movie);

    // PostProcessOverlay structs & enum
    let pp_iface = t.class("IUpdatePostProcessOverride", object);
    let pp_phase = toy_enum(
        &mut t,
        pp_iface,
        "EPostProcessOverrideUpdatePhase",
        &[
            "PPUPDATEPHASE_None",
            "PPUPDATEPHASE_TransitionIn",
            "PPUPDATEPHASE_TransitionHold",
            "PPUPDATEPHASE_TransitionOut",
        ],
    );
    let pp_overlay = toy_struct(&mut t, pp_iface, "PostProcessOverlay", None);
    t.prop("Name", pp_overlay, "OverlayName", 0, 0);
    t.prop("Float", pp_overlay, "MinTransitionInDuration", 0, 0);
    t.prop("Float", pp_overlay, "MaxTransitionInDuration", 0, 0);
    t.prop("Float", pp_overlay, "MinTransitionHoldDuration", 0, 0);
    t.prop("Float", pp_overlay, "MaxTransitionHoldDuration", 0, 0);
    t.prop("Float", pp_overlay, "MinTransitionOutDuration", 0, 0);
    t.prop("Float", pp_overlay, "MaxTransitionOutDuration", 0, 0);
    t.prop("Bool", pp_overlay, "ClearOverlayQueueAfterTransition", 0, 0);

    let wpc = t.class("WillowPlayerController", pc);
    let pp_info = toy_struct(&mut t, wpc, "PostProcessOverlayInfo", None);
    t.prop("Struct", pp_info, "PostProcessOverlay", 0, pp_overlay);
    t.prop("Float", pp_info, "SceneInterpolationPhaseTime", 0, 0);
    t.prop("Float", pp_info, "SceneInterpolationDuration", 0, 0);
    t.prop("Byte", pp_info, "PostProcessOverlayPhase", 0, pp_phase);

    toy_array_of(&mut t, wpc, "PostProcessOverlayList", "Struct", pp_info);
    t.prop("Float", wpc, "PostProcessDurationMultiplier", 0, 0);
    let chain_rec = toy_struct(&mut t, wpc, "PostProcessChainRecord", None);
    t.prop("Int", chain_rec, "Tag", 0, 0);
    toy_array_of(&mut t, wpc, "PostProcessChainRecords", "Struct", chain_rec);

    let isa_enum = toy_enum(
        &mut t,
        wpc,
        "EInstinctSkillActions",
        &[
            "ISA_Targeting",
            "ISA_Targeted",
            "ISA_KilledEnemy",
            "ISA_AppliedStatusEffect",
            "ISA_CriticalHit",
            "ISA_TookPhysicalDamage",
            "ISA_GaveDamage",
            "ISA_TookStatusEffectDamage",
            "ISA_ScoredHit",
            "ISA_DealtExplosiveDamage",
            "ISA_FriendWentDown",
        ],
    );

    native_fn(
        &mut t,
        wpc,
        "SetupPostProcessOverlay",
        &[("Int", "Index", 0, 0), ("Bool", "bReset", 0, 0)],
        None,
    );
    native_fn(&mut t, wpc, "UpdatePlayerPostProcessOverlay", &[("Float", "DeltaTime", 0, 0)], None);
    native_fn(&mut t, wpc, "TickPostProcessChainModifiers", &[("Float", "DeltaTime", 0, 0)], None);
    native_fn(&mut t, wpc, "NotifyInstinctSkillAction", &[("Byte", "SkillAction", 0, isa_enum)], None);
    native_fn(&mut t, wpc, "PlayUIAkEvent", &[("Object", "Event", 0, object)], None);
    native_fn(&mut t, wpc, "GetHUDMovie", &[], Some(("Object", movie)));

    // WillowWeapon
    let weapon = t.class("WillowWeapon", actor);
    let zoom_enum = toy_enum(
        &mut t,
        weapon,
        "EZoomState",
        &["ZST_NotZoomed", "ZST_ZoomingIn", "ZST_Zoomed", "ZST_ZoomingOut"],
    );
    t.prop("Byte", weapon, "ZoomState", 0, zoom_enum);
    native_fn(&mut t, weapon, "bZoomed", &[], Some(("Bool", 0)));

    // InstanceData on WillowPawn
    let idata_holder = t.class("IInstanceDataMirror", object);
    let idt_enum = toy_enum(
        &mut t,
        idata_holder,
        "EInstanceDataType",
        &[
            "IDT_Bool",
            "IDT_Int",
            "IDT_Float",
            "IDT_Vector",
            "IDT_Object",
            "IDT_ActorComponent",
        ],
    );
    let comp_data = toy_struct(&mut t, idata_holder, "ComponentData", None);
    t.prop("Object", comp_data, "Component", 0, object);
    let union = toy_struct(&mut t, idata_holder, "InstanceDataUnion", None);
    t.prop("Byte", union, "Type", 0, idt_enum);
    t.prop("Struct", union, "ComponentData", 0, comp_data);
    let data_set = toy_struct(&mut t, idata_holder, "InstanceDataSet", None);
    toy_array_of(&mut t, data_set, "Data", "Struct", union);

    let wpawn = t.class("WillowPawn", pawn);
    t.prop("Struct", wpawn, "InstanceDataState", 0, data_set);
    native_fn(&mut t, wpawn, "SetInstanceDataOwnerVisibility", &[("Bool", "bVisible", 0, 0)], None);

    let wppawn = t.class("WillowPlayerPawn", wpawn);
    t.prop("Int", wppawn, "UseInjuredDefinitionOverride", 0, 0);
    native_fn(&mut t, wppawn, "UpdateInjuredOverrideAnimNode", &[], None);

    // WillowAnimNodeBlendSwitch (inherits Engine.AnimNode!)
    let switch_node = t.class("WillowAnimNodeBlendSwitch", anim_node);
    t.prop("Name", switch_node, "DesiredSwitch", 0, 0);
    toy_array_of(&mut t, switch_node, "ChildSwitches", "Name", 0);

    // PlayerEventProviderDefinition (imports GearboxFramework.BehaviorConsumerHandle as in cooked packages)
    let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let handle = t.p.add_import("Core", "ScriptStruct", gbx_pkg, "BehaviorConsumerHandle");
    let wrong_handle = toy_struct(&mut t, 0, "WrongHandleStruct", None);
    t.prop("Int", wrong_handle, "PID", 0, 0);
    let pepd = t.class("PlayerEventProviderDefinition", object);
    t.prop("Object", pepd, "BehaviorProviderDefinition", 0, object);
    t.prop("Struct", pepd, "DummyWrongHandle", 0, wrong_handle);
    native_fn(
        &mut t,
        pepd,
        "OnPlayerEvent",
        &[
            ("Struct", "TheConsumerHandle", CPF_OUT, handle),
            ("Byte", "EventOutput", 0, 0),
            ("Object", "Instigator", CPF_OPT, object),
            ("Object", "Other", CPF_OPT, object),
        ],
        None,
    );

    // WillowBaseStats / WillowPlayerStats
    let base_stats = t.class("WillowBaseStats", object);
    native_fn(
        &mut t,
        base_stats,
        "IncrementIntStat",
        &[("Name", "StatId", 0, 0), ("Int", "IncAmount", CPF_OPT, 0)],
        None,
    );
    let _player_stats = t.class("WillowPlayerStats", base_stats);

    // Cold unloaded instances reachable lazily through ColdHolder exports
    let holder_cls = t.class("WillowColdHolder", object);
    t.prop("Object", holder_cls, "Target", 0, object);
    let cold_ctrl = cold_export(&mut t, wpc, "ColdController");
    let cold_weap = cold_export(&mut t, weapon, "ColdWeapon");
    let cold_stats = cold_export(&mut t, base_stats, "ColdBaseStats");
    let p1 = obj_prop_payload(&mut t, "Target", cold_ctrl);
    t.p.add_export_with(Export::new(holder_cls, "HoldColdController", p1));
    let p2 = obj_prop_payload(&mut t, "Target", cold_weap);
    t.p.add_export_with(Export::new(holder_cls, "HoldColdWeapon", p2));
    let p3 = obj_prop_payload(&mut t, "Target", cold_stats);
    t.p.add_export_with(Export::new(holder_cls, "HoldColdBaseStats", p3));

    t.build()
}

fn setup_vm(tag: &str, mode: ParityMode) -> (Vm, std::path::PathBuf) {
    let dir = temp_dir(tag);
    std::fs::write(dir.join("Engine.upk"), build_engine_pkg()).unwrap();
    std::fs::write(dir.join("GearboxFramework.upk"), build_gearbox_pkg()).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), build_willow_pkg()).unwrap();
    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let attrs = AttributeSystem::standard().unwrap();
    let policy = match mode {
        ParityMode::Off => StubPolicy::refuse_all(),
        ParityMode::Reference => StubPolicy::LogAndZero,
    };
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode).with_stub_policy(policy);
    ow_vm::natives_core::register(&mut vm).unwrap();
    crate::hit::Pack.register(&mut vm).unwrap();
    (vm, dir)
}

/// Fetches a genuine unloaded lazy handle referenced by a `ColdHolder` export (verifies `is_unloaded == true`).
fn lazy_ref(vm: &mut Vm, holder_path: &str) -> ObjRef {
    let path = ObjectPath::parse(holder_path).unwrap();
    let holder = vm.defs.find(&mut vm.space, &path).unwrap().unwrap();
    let Value::Object(Some(target)) = get_prop(vm, holder, "Target") else {
        panic!("holder {holder_path} did not hold an object");
    };
    assert!(vm.defs.is_unloaded(&vm.space, target), "{holder_path} target must be unloaded");
    target
}

fn prop(vm: &Vm, obj: ObjRef, name: &str) -> PropId {
    let c = vm.space.heap.get(obj).unwrap().class;
    vm.space.prop(c, name).unwrap_or_else(|| panic!("no prop {name}"))
}

fn set_prop(vm: &mut Vm, obj: ObjRef, name: &str, val: Value) {
    let p = prop(vm, obj, name);
    vm.space.write(obj, PropAddr::scalar(p), val).unwrap();
}

fn get_prop(vm: &Vm, obj: ObjRef, name: &str) -> Value {
    let p = prop(vm, obj, name);
    vm.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
}

fn make_overlay_info(
    vm: &Vm,
    ctrl: ObjRef,
    in_minmax: (f32, f32),
    hold_minmax: (f32, f32),
    out_minmax: (f32, f32),
    clear_after: bool,
    phase: u8,
    phase_time: f32,
    duration: f32,
) -> Value {
    let p_list = prop(vm, ctrl, "PostProcessOverlayList");
    let PropKind::Array(inner) = &vm.space.classes.decl(p_list).unwrap().kind else {
        panic!("expected array");
    };
    let zero = vm.space.classes.zero_value(inner);
    let (ov0, _) = struct_get(vm, &zero, "PostProcessOverlay", "test").unwrap();
    let ov = struct_set_fields(
        vm,
        ov0,
        &[
            ("MinTransitionInDuration", Value::Float(in_minmax.0)),
            ("MaxTransitionInDuration", Value::Float(in_minmax.1)),
            ("MinTransitionHoldDuration", Value::Float(hold_minmax.0)),
            ("MaxTransitionHoldDuration", Value::Float(hold_minmax.1)),
            ("MinTransitionOutDuration", Value::Float(out_minmax.0)),
            ("MaxTransitionOutDuration", Value::Float(out_minmax.1)),
            ("ClearOverlayQueueAfterTransition", Value::Bool(clear_after)),
        ],
        "test",
    )
    .unwrap();
    struct_set_fields(
        vm,
        &zero,
        &[
            ("PostProcessOverlay", ov),
            ("PostProcessOverlayPhase", Value::Byte(phase)),
            ("SceneInterpolationPhaseTime", Value::Float(phase_time)),
            ("SceneInterpolationDuration", Value::Float(duration)),
        ],
        "test",
    )
    .unwrap()
}

fn expect_not_yet(err: VmError, want: Missing) -> ow_core::NotYet {
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, want, "expected {want:?}, got {n:?}");
            assert!(!ow_core::notyet::is_partial_writes(&n.what), "unexpected partial-writes prefix: {}", n.what);
            n
        }
        other => panic!("expected NotYet({want:?}), got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Test 1: SetupPostProcessOverlay + UpdatePlayerPostProcessOverlay (§7 item 1 + Sol r1 #1)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn setup_and_update_post_process_overlay_full_lifecycle() {
    let (mut vm, _dir) = setup_vm("pp-overlay", ParityMode::Off);
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let ctrl = vm.instantiate(wpc_cls, "PC").unwrap();
    set_prop(&mut vm, ctrl, "PostProcessDurationMultiplier", Value::Float(1.0));

    let f_setup = vm.find_function(SETUP_POST_PROCESS_OVERLAY).unwrap();
    let f_update = vm.find_function(UPDATE_PLAYER_POST_PROCESS_OVERLAY).unwrap();

    // Out-of-bounds indices (-1, 0 on empty) -> zero writes.
    let w0 = vm.space.heap.committed_writes();
    vm.call(f_setup, Some(ctrl), vec![Value::Int(-1), Value::Bool(true)]).unwrap();
    vm.call(f_setup, Some(ctrl), vec![Value::Int(0), Value::Bool(false)]).unwrap();
    vm.call(f_update, Some(ctrl), vec![Value::Float(0.5)]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w0, "OOB and empty list write nothing");

    // L13-like overlay: In=1.0, Hold=-1.0 (hold forever), Out=0.0.
    let ov_hold_forever = make_overlay_info(&vm, ctrl, (1.0, 1.0), (-1.0, -1.0), (0.0, 0.0), false, 2, 0.5, -1.0);
    set_prop(&mut vm, ctrl, "PostProcessOverlayList", Value::array(vec![ov_hold_forever]));

    // bReset = true resets phase to None and duration to 0.0, then transitions to TransitionIn (1), duration 1.0, time 0.0.
    vm.call(f_setup, Some(ctrl), vec![Value::Int(0), Value::Bool(true)]).unwrap();
    let list = get_prop(&vm, ctrl, "PostProcessOverlayList");
    let e0 = &list.elements().unwrap()[0];
    assert_eq!(s_byte(&vm, e0, "PostProcessOverlayPhase", "t").unwrap(), 1);
    assert_eq!(s_float(&vm, e0, "SceneInterpolationDuration", "t").unwrap(), 1.0);
    assert_eq!(s_float(&vm, e0, "SceneInterpolationPhaseTime", "t").unwrap(), 0.0);

    // Tick 0.5 -> phase time 0.5, stays in TransitionIn (1).
    vm.call(f_update, Some(ctrl), vec![Value::Float(0.5)]).unwrap();
    let list = get_prop(&vm, ctrl, "PostProcessOverlayList");
    let e0 = &list.elements().unwrap()[0];
    assert_eq!(s_byte(&vm, e0, "PostProcessOverlayPhase", "t").unwrap(), 1);
    assert!((s_float(&vm, e0, "SceneInterpolationPhaseTime", "t").unwrap() - 0.5).abs() < 1e-6);

    // Tick 0.6 -> 1.1 > 1.0 strictly -> transitions to TransitionHold (2) with duration -1.0, time 0.0.
    vm.call(f_update, Some(ctrl), vec![Value::Float(0.6)]).unwrap();
    let list = get_prop(&vm, ctrl, "PostProcessOverlayList");
    let e0 = &list.elements().unwrap()[0];
    assert_eq!(s_byte(&vm, e0, "PostProcessOverlayPhase", "t").unwrap(), 2);
    assert_eq!(s_float(&vm, e0, "SceneInterpolationDuration", "t").unwrap(), -1.0);
    assert_eq!(s_float(&vm, e0, "SceneInterpolationPhaseTime", "t").unwrap(), 0.0);

    // Subsequent tick 1.0 -> hits hold-forever guard (duration < 0.0), stays pinned in Hold (2)!
    vm.call(f_update, Some(ctrl), vec![Value::Float(1.0)]).unwrap();
    let list = get_prop(&vm, ctrl, "PostProcessOverlayList");
    assert_eq!(list.elements().unwrap().len(), 1, "hold-forever entry must not be removed");
    let e0 = &list.elements().unwrap()[0];
    assert_eq!(s_byte(&vm, e0, "PostProcessOverlayPhase", "t").unwrap(), 2);
    assert_eq!(s_float(&vm, e0, "SceneInterpolationDuration", "t").unwrap(), -1.0);

    // Positive Hold -> Out with ClearOverlayQueueAfterTransition = true prunes neighbors and puts active entry at slot 0.
    let dummy_before = make_overlay_info(&vm, ctrl, (1.0, 1.0), (1.0, 1.0), (1.0, 1.0), false, 0, 0.0, 0.0);
    let clearing = make_overlay_info(&vm, ctrl, (0.0, 0.0), (0.5, 0.5), (0.25, 0.25), true, 2, 0.4, 0.5);
    let dummy_after = make_overlay_info(&vm, ctrl, (1.0, 1.0), (1.0, 1.0), (1.0, 1.0), false, 0, 0.0, 0.0);
    set_prop(&mut vm, ctrl, "PostProcessOverlayList", Value::array(vec![dummy_before, clearing, dummy_after]));

    vm.call(f_update, Some(ctrl), vec![Value::Float(0.2)]).unwrap();
    let list = get_prop(&vm, ctrl, "PostProcessOverlayList");
    assert_eq!(list.elements().unwrap().len(), 1, "ClearOverlayQueueAfterTransition prunes all other entries");
    let e0 = &list.elements().unwrap()[0];
    assert_eq!(s_byte(&vm, e0, "PostProcessOverlayPhase", "t").unwrap(), 3);
    assert_eq!(s_float(&vm, e0, "SceneInterpolationDuration", "t").unwrap(), 0.25);

    // Finishing TransitionOut removes the entry.
    vm.call(f_update, Some(ctrl), vec![Value::Float(0.3)]).unwrap();
    assert!(get_prop(&vm, ctrl, "PostProcessOverlayList").elements().unwrap().is_empty());

    // Sol r1 #1: Min != Max refuses with NotPorted and ZERO partial writes (even with bReset = true).
    let rng_ov = make_overlay_info(&vm, ctrl, (0.5, 1.5), (0.0, 0.0), (0.0, 0.0), false, 2, 0.25, 1.0);
    set_prop(&mut vm, ctrl, "PostProcessOverlayList", Value::array(vec![rng_ov]));
    let w_before = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_setup, Some(ctrl), vec![Value::Int(0), Value::Bool(true)]).unwrap_err(),
        Missing::NotPorted,
    );
    assert_eq!(vm.space.heap.committed_writes(), w_before, "Min != Max must perform zero writes");

    // PR #881 r1 finding 7: Branch-lazy bound reads & non-finite `NotRead`!
    // (a) NaN in an UNUSED bound (Out = NaN) does NOT block a valid None -> TransitionIn transition.
    let lazy_in_ov = make_overlay_info(&vm, ctrl, (1.0, 1.0), (0.0, 0.0), (f32::NAN, f32::NAN), false, 0, 0.0, 0.0);
    set_prop(&mut vm, ctrl, "PostProcessOverlayList", Value::array(vec![lazy_in_ov]));
    vm.call(f_setup, Some(ctrl), vec![Value::Int(0), Value::Bool(false)]).unwrap();
    let list = get_prop(&vm, ctrl, "PostProcessOverlayList");
    let e0 = &list.elements().unwrap()[0];
    assert_eq!(s_byte(&vm, e0, "PostProcessOverlayPhase", "t").unwrap(), 1);
    assert_eq!(s_float(&vm, e0, "SceneInterpolationDuration", "t").unwrap(), 1.0);

    // (b) NaN in UNUSED bounds does NOT block removing an entry already in TransitionOut (3).
    let lazy_rm_ov = make_overlay_info(&vm, ctrl, (f32::NAN, f32::NAN), (f32::NAN, f32::NAN), (f32::NAN, f32::NAN), false, 3, 0.5, 0.25);
    set_prop(&mut vm, ctrl, "PostProcessOverlayList", Value::array(vec![lazy_rm_ov]));
    vm.call(f_setup, Some(ctrl), vec![Value::Int(0), Value::Bool(false)]).unwrap();
    assert!(get_prop(&vm, ctrl, "PostProcessOverlayList").elements().unwrap().is_empty());

    // (c) NaN in the SELECTED transition bound returns typed NotRead with ZERO writes.
    let nan_sel_ov = make_overlay_info(&vm, ctrl, (f32::NAN, 1.0), (0.0, 0.0), (0.0, 0.0), false, 0, 0.0, 0.0);
    set_prop(&mut vm, ctrl, "PostProcessOverlayList", Value::array(vec![nan_sel_ov]));
    let w_nan = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_setup, Some(ctrl), vec![Value::Int(0), Value::Bool(false)]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w_nan, "non-finite selected bound writes nothing");

    // (d) Non-finite SceneInterpolationDuration when !bReset returns typed NotRead with ZERO writes.
    let nan_dur_ov = make_overlay_info(&vm, ctrl, (1.0, 1.0), (0.0, 0.0), (0.0, 0.0), false, 1, 0.0, f32::INFINITY);
    set_prop(&mut vm, ctrl, "PostProcessOverlayList", Value::array(vec![nan_dur_ov]));
    let w_dur = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_setup, Some(ctrl), vec![Value::Int(0), Value::Bool(false)]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w_dur, "non-finite duration writes nothing");

    // Non-finite DeltaTime rejected as Script error with zero writes.
    assert!(matches!(
        vm.call(f_update, Some(ctrl), vec![Value::Float(f32::NAN)]).unwrap_err(),
        VmError::Script { .. }
    ));
    assert_eq!(vm.space.heap.committed_writes(), w_dur);

    // Cold/unloaded receiver refuses with NotRead and zero loads.
    let cold = lazy_ref(&mut vm, "WillowGame.HoldColdController");
    let l0 = vm.defs.load_transitions();
    expect_not_yet(
        vm.call(f_setup, Some(cold), vec![Value::Int(0), Value::Bool(false)]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.defs.load_transitions(), l0);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 2: TickPostProcessChainModifiers guard precedence + R1 (§7 item 2 + Sol r1 #3)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn tick_post_process_chain_modifiers_guard_precedence_and_r1() {
    let (mut vm, _dir) = setup_vm("pp-chain", ParityMode::Off);
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let wi_cls = vm.find_class("Engine.WorldInfo").unwrap();
    let ctrl = vm.instantiate(wpc_cls, "PC").unwrap();
    let wi = vm.instantiate(wi_cls, "WI").unwrap();
    let f_tick = vm.find_function(TICK_POST_PROCESS_CHAIN_MODIFIERS).unwrap();

    let p_recs = prop(&vm, ctrl, "PostProcessChainRecords");
    let PropKind::Array(inner) = &vm.space.classes.decl(p_recs).unwrap().kind else {
        panic!("expected array");
    };
    let rec0 = vm.space.classes.zero_value(inner);

    // Guard precedence #1: WorldInfo == None with non-empty records -> exact no-op even with HeadlessPresentation OFF!
    set_prop(&mut vm, ctrl, "WorldInfo", Value::Object(None));
    set_prop(&mut vm, ctrl, "PostProcessChainRecords", Value::array(vec![rec0.clone()]));
    let w0 = vm.space.heap.committed_writes();
    let log0 = vm.log.len();
    vm.call(f_tick, Some(ctrl), vec![Value::Float(0.016)]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w0);
    assert_eq!(vm.log.len(), log0);

    // Guard precedence #2: WorldInfo != None with empty records -> exact no-op even with HeadlessPresentation OFF!
    set_prop(&mut vm, ctrl, "WorldInfo", Value::Object(Some(wi)));
    set_prop(&mut vm, ctrl, "PostProcessChainRecords", Value::array(vec![]));
    let w1 = vm.space.heap.committed_writes();
    vm.call(f_tick, Some(ctrl), vec![Value::Float(0.016)]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w1);
    assert_eq!(vm.log.len(), log0);

    // Non-empty records + WorldInfo != None + HeadlessPresentation OFF -> NotPorted, zero writes.
    set_prop(&mut vm, ctrl, "PostProcessChainRecords", Value::array(vec![rec0]));
    let w2 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_tick, Some(ctrl), vec![Value::Float(0.016)]).unwrap_err(), Missing::NotPorted);
    assert_eq!(vm.space.heap.committed_writes(), w2);

    // HeadlessPresentation ON -> logs harness input and returns Ok(()).
    enable_headless_presentation(&mut vm).unwrap();
    let log_before = vm.log.len();
    vm.call(f_tick, Some(ctrl), vec![Value::Float(0.016)]).unwrap();
    assert_eq!(vm.log.len(), log_before + 1);
    assert_eq!(vm.log.last().unwrap(), TICK_PP_CHAIN_HEADLESS_LINE);
    assert_eq!(vm.space.heap.committed_writes(), w2);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 3: WillowWeapon.bZoomed (§7 item 3)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn weapon_b_zoomed_states_and_unloaded() {
    let (mut vm, _dir) = setup_vm("zoomed", ParityMode::Off);
    let weap_cls = vm.find_class("WillowGame.WillowWeapon").unwrap();
    let weap = vm.instantiate(weap_cls, "W").unwrap();
    let f_zoomed = vm.find_function(WEAPON_B_ZOOMED).unwrap();

    for (state, expect) in [(0u8, false), (1, true), (2, true), (3, true)] {
        set_prop(&mut vm, weap, "ZoomState", Value::Byte(state));
        let w0 = vm.space.heap.committed_writes();
        let ret = vm.call(f_zoomed, Some(weap), vec![]).unwrap().ret;
        assert_eq!(ret, Value::Bool(expect), "ZoomState={state}");
        assert_eq!(vm.space.heap.committed_writes(), w0);
    }

    let cold = lazy_ref(&mut vm, "WillowGame.HoldColdWeapon");
    let l0 = vm.defs.load_transitions();
    expect_not_yet(vm.call(f_zoomed, Some(cold), vec![]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.defs.load_transitions(), l0);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 4: SetInstanceDataOwnerVisibility + SetOwnerNoSee + equal-value schema check + late failure atomicity
// ---------------------------------------------------------------------------------------------------------------

fn make_idata_entry(vm: &Vm, pawn: ObjRef, ty: u8, comp: Option<ObjRef>) -> Value {
    let state = get_prop(vm, pawn, "InstanceDataState");
    let (_, data_decl) = struct_get(vm, &state, "Data", "t").unwrap();
    let PropKind::Array(union_k) = &data_decl.kind else {
        panic!("expected array");
    };
    let zero_u = vm.space.classes.zero_value(union_k);
    let (cd0, _) = struct_get(vm, &zero_u, "ComponentData", "t").unwrap();
    let cd = struct_set_fields(vm, cd0, &[("Component", Value::Object(comp))], "t").unwrap();
    struct_set_fields(vm, &zero_u, &[("Type", Value::Byte(ty)), ("ComponentData", cd)], "t").unwrap()
}

fn set_idata(vm: &mut Vm, pawn: ObjRef, entries: Vec<Value>) {
    let state = get_prop(vm, pawn, "InstanceDataState");
    let next = struct_set_fields(vm, &state, &[("Data", Value::array(entries))], "t").unwrap();
    set_prop(vm, pawn, "InstanceDataState", next);
}

#[test]
fn set_instance_data_owner_visibility_and_owner_no_see_rules() {
    let (mut vm, _dir) = setup_vm("idata-vis", ParityMode::Off);
    let pawn_cls = vm.find_class("WillowGame.WillowPawn").unwrap();
    let prim_cls = vm.find_class("Engine.PrimitiveComponent").unwrap();
    let bad_prim_cls = vm.find_class("Engine.BadScenePrimitiveComponent").unwrap();
    let ac_cls = vm.find_class("Engine.ActorComponent").unwrap();
    let actor_cls = vm.find_class("Engine.Actor").unwrap();

    let pawn = vm.instantiate(pawn_cls, "P").unwrap();
    let c1 = vm.instantiate(prim_cls, "C1").unwrap();
    let c_ignored = vm.instantiate(prim_cls, "CIgnored").unwrap();
    let c_non_prim = vm.instantiate(ac_cls, "CAc").unwrap();
    let c_bad_scene = vm.instantiate(bad_prim_cls, "CBadScene").unwrap();
    set_prop(&mut vm, c_ignored, "bIgnoreOwnerHidden", Value::Bool(true));

    let f_vis = vm.find_function(SET_INSTANCE_DATA_OWNER_VISIBILITY).unwrap();
    let f_no_see = vm.find_function(SET_OWNER_NO_SEE_PATH).unwrap();

    // Sol r2 #1: Equal-value malformed-declaration check! Even when bOwnerNoSee already equals false,
    // malformed `Scene` (Int instead of Struct) MUST fail with VmError::Script BEFORE the equality shortcut!
    assert_eq!(get_prop(&vm, c_bad_scene, "bOwnerNoSee"), Value::Bool(false));
    assert!(matches!(
        vm.call(f_no_see, Some(c_bad_scene), vec![Value::Bool(false)]).unwrap_err(),
        VmError::Script { .. }
    ));

    // Filtering: empty, non-IDT_ActorComponent, non-PrimitiveComponent, bIgnoreOwnerHidden -> zero writes.
    let filtered = vec![
        make_idata_entry(&vm, pawn, 1, Some(c1)),
        make_idata_entry(&vm, pawn, 5, Some(c_non_prim)),
        make_idata_entry(&vm, pawn, 5, Some(c_ignored)),
        make_idata_entry(&vm, pawn, 5, None),
    ];
    set_idata(&mut vm, pawn, filtered);
    let w0 = vm.space.heap.committed_writes();
    vm.call(f_vis, Some(pawn), vec![Value::Bool(false)]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w0, "filtered entries write nothing");

    // Unowned PrimitiveComponent: inverted polarity (bVisible=false -> bOwnerNoSee=true; bVisible=true -> bOwnerNoSee=false).
    let single_c1 = vec![make_idata_entry(&vm, pawn, 5, Some(c1))];
    set_idata(&mut vm, pawn, single_c1);
    vm.call(f_vis, Some(pawn), vec![Value::Bool(false)]).unwrap();
    assert_eq!(get_prop(&vm, c1, "bOwnerNoSee"), Value::Bool(true));
    assert_eq!(get_prop(&vm, c1, "bNeedsReattach"), Value::Bool(true));

    set_prop(&mut vm, c1, "bNeedsReattach", Value::Bool(false));
    vm.call(f_vis, Some(pawn), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(&vm, c1, "bOwnerNoSee"), Value::Bool(false));
    assert_eq!(get_prop(&vm, c1, "bNeedsReattach"), Value::Bool(true));

    // Equality shortcut on valid declarations: even with non-zero Scene, equal value writes nothing!
    let scene0 = get_prop(&vm, c1, "Scene");
    let nonzero_scene = struct_set_fields(&vm, &scene0, &[("Dummy", Value::Int(7))], "t").unwrap();
    set_prop(&mut vm, c1, "Scene", nonzero_scene);
    let w_eq = vm.space.heap.committed_writes();
    vm.call(f_no_see, Some(c1), vec![Value::Bool(false)]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w_eq, "equal value shortcut writes nothing");

    // Late failure atomicity: c_ok (index 0) would mutate, c1 (index 1) fails on REATTACH_SCENE -> ZERO writes!
    let c_ok = vm.instantiate(prim_cls, "COk").unwrap();
    let pair_scene = vec![make_idata_entry(&vm, pawn, 5, Some(c_ok)), make_idata_entry(&vm, pawn, 5, Some(c1))];
    set_idata(&mut vm, pawn, pair_scene);
    let w_atom = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_vis, Some(pawn), vec![Value::Bool(false)]).unwrap_err(),
        Missing::LayerAbsent(ow_world::world::component_setters::SCENE_RENDER_LAYER),
    );
    assert_eq!(vm.space.heap.committed_writes(), w_atom, "late REATTACH_SCENE refusal must write zero");
    assert_eq!(get_prop(&vm, c_ok, "bOwnerNoSee"), Value::Bool(false));

    // Late failure with unloaded component at index 1 -> NotRead, zero writes on c_ok, zero loads.
    let cold_owner = lazy_ref(&mut vm, "Engine.HoldColdOwner");
    let pair_cold = vec![make_idata_entry(&vm, pawn, 5, Some(c_ok)), make_idata_entry(&vm, pawn, 5, Some(cold_owner))];
    set_idata(&mut vm, pawn, pair_cold);
    let w_cold = vm.space.heap.committed_writes();
    let l0 = vm.defs.load_transitions();
    expect_not_yet(vm.call(f_vis, Some(pawn), vec![Value::Bool(false)]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w_cold);
    assert_eq!(vm.defs.load_transitions(), l0);

    // Owned static actor: HeadlessPresentation OFF -> NotPorted, zero writes on c_ok (late failure at index 1)!
    let static_owner = vm.instantiate(actor_cls, "StaticOwner").unwrap();
    set_prop(&mut vm, static_owner, "bStatic", Value::Bool(true));
    let c_owned = vm.instantiate(prim_cls, "COwned").unwrap();
    set_prop(&mut vm, c_owned, "Owner", Value::Object(Some(static_owner)));
    let pair_owned = vec![make_idata_entry(&vm, pawn, 5, Some(c_ok)), make_idata_entry(&vm, pawn, 5, Some(c_owned))];
    set_idata(&mut vm, pawn, pair_owned);
    let w_off = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_vis, Some(pawn), vec![Value::Bool(false)]).unwrap_err(), Missing::NotPorted);
    assert_eq!(vm.space.heap.committed_writes(), w_off, "late R3-disabled refusal must leave c_ok untouched");
    assert_eq!(get_prop(&vm, c_ok, "bOwnerNoSee"), Value::Bool(false));

    // Enable HeadlessPresentation:
    enable_headless_presentation(&mut vm).unwrap();

    // Unloaded owner: STILL LayerAbsent(DEFS_LAYER) even with HeadlessPresentation ON!
    let c_cold_owner = vm.instantiate(prim_cls, "CColdOwner").unwrap();
    set_prop(&mut vm, c_cold_owner, "Owner", Value::Object(Some(cold_owner)));
    expect_not_yet(
        vm.call(f_no_see, Some(c_cold_owner), vec![Value::Bool(true)]).unwrap_err(),
        Missing::LayerAbsent(ow_world::world::component_setters::DEFS_LAYER),
    );

    // Ownerless non-zero Scene: STILL LayerAbsent(SCENE_RENDER_LAYER) even with HeadlessPresentation ON!
    expect_not_yet(
        vm.call(f_no_see, Some(c1), vec![Value::Bool(true)]).unwrap_err(),
        Missing::LayerAbsent(ow_world::world::component_setters::SCENE_RENDER_LAYER),
    );

    // Active static owner WITH HeadlessPresentation ON -> commits both c_ok and c_owned + logs harness input!
    let log_before = vm.log.len();
    vm.call(f_vis, Some(pawn), vec![Value::Bool(false)]).unwrap();
    assert_eq!(get_prop(&vm, c_ok, "bOwnerNoSee"), Value::Bool(true));
    assert_eq!(get_prop(&vm, c_owned, "bOwnerNoSee"), Value::Bool(true));
    assert_eq!(get_prop(&vm, c_owned, "bNeedsReattach"), Value::Bool(true));
    assert_eq!(vm.log.len(), log_before + 1);
    assert_eq!(vm.log.last().unwrap(), SET_OWNER_NO_SEE_HEADLESS_LINE);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 5: WillowPlayerPawn.UpdateInjuredOverrideAnimNode (§7 item 5)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn update_injured_override_anim_node_rules() {
    let (mut vm, _dir) = setup_vm("injured-anim", ParityMode::Off);
    let pawn_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let mesh_cls = vm.find_class("Engine.MeshComponent").unwrap();
    let tree_cls = vm.find_class("Engine.AnimTree").unwrap();
    let sw_cls = vm.find_class("WillowGame.WillowAnimNodeBlendSwitch").unwrap();
    let base_node_cls = vm.find_class("Engine.AnimNode").unwrap();

    let pawn = vm.instantiate(pawn_cls, "Maya").unwrap();
    let f_upd = vm.find_function(UPDATE_INJURED_OVERRIDE_ANIM_NODE).unwrap();

    // Mesh == None -> exact no-op.
    let w0 = vm.space.heap.committed_writes();
    vm.call(f_upd, Some(pawn), vec![]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Mesh.Animations == None -> exact no-op.
    let mesh = vm.instantiate(mesh_cls, "Mesh").unwrap();
    set_prop(&mut vm, pawn, "Mesh", Value::Object(Some(mesh)));
    let w1 = vm.space.heap.committed_writes();
    vm.call(f_upd, Some(pawn), vec![]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w1);

    // Empty AnimTickArray -> NotRead (NO_TICK_LIST).
    let tree = vm.instantiate(tree_cls, "Tree").unwrap();
    set_prop(&mut vm, mesh, "Animations", Value::Object(Some(tree)));

    // PR #881 r1 finding 8: mismatched SkelComponent (None or another mesh) -> NotRead (NO_TICK_LIST), zero writes!
    let sw = vm.instantiate(sw_cls, "Sw").unwrap();
    let n_inj = vm.space.names.intern("injuredoverride");
    let n_on = vm.space.names.intern("UseOverride");
    let n_off = vm.space.names.intern("Normal");
    set_prop(&mut vm, sw, "NodeName", Value::Name(n_inj));
    set_prop(&mut vm, sw, "ChildSwitches", Value::array(vec![Value::Name(n_on), Value::Name(n_off)]));
    set_prop(&mut vm, mesh, "AnimTickArray", Value::array(vec![Value::Object(Some(sw))]));
    let w_mis = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_upd, Some(pawn), vec![]).unwrap_err(), Missing::NotRead);
    let other_mesh = vm.instantiate(mesh_cls, "OtherMesh").unwrap();
    set_prop(&mut vm, tree, "SkelComponent", Value::Object(Some(other_mesh)));
    let w_mis2 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_upd, Some(pawn), vec![]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w_mis2);
    let _ = w_mis;

    // Point tree.SkelComponent at the live mesh, then verify empty AnimTickArray -> NotRead (NO_TICK_LIST).
    set_prop(&mut vm, tree, "SkelComponent", Value::Object(Some(mesh)));
    set_prop(&mut vm, mesh, "AnimTickArray", Value::array(vec![]));
    expect_not_yet(vm.call(f_upd, Some(pawn), vec![]).unwrap_err(), Missing::NotRead);

    // Non-matching node -> exact no-op.
    let other_node = vm.instantiate(base_node_cls, "Other").unwrap();
    let n_other = vm.space.names.intern("SomethingElse");
    set_prop(&mut vm, other_node, "NodeName", Value::Name(n_other));
    set_prop(&mut vm, mesh, "AnimTickArray", Value::array(vec![Value::Object(Some(other_node))]));
    let w2 = vm.space.heap.committed_writes();
    vm.call(f_upd, Some(pawn), vec![]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w2);

    // Matching WillowAnimNodeBlendSwitch named 'injuredoverride' (case-insensitive):
    set_prop(&mut vm, mesh, "AnimTickArray", Value::array(vec![Value::Object(Some(other_node)), Value::Object(Some(sw))]));

    set_prop(&mut vm, pawn, "UseInjuredDefinitionOverride", Value::Int(1));
    vm.call(f_upd, Some(pawn), vec![]).unwrap();
    assert_eq!(get_prop(&vm, sw, "DesiredSwitch"), Value::Name(n_on));

    set_prop(&mut vm, pawn, "UseInjuredDefinitionOverride", Value::Int(0));
    vm.call(f_upd, Some(pawn), vec![]).unwrap();
    assert_eq!(get_prop(&vm, sw, "DesiredSwitch"), Value::Name(n_off));
}

// ---------------------------------------------------------------------------------------------------------------
// Test 6: NotifyInstinctSkillAction in Off (owned by second_wind) vs Reference (§7 item 6)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn notify_instinct_skill_action_off_and_reference() {
    let (mut vm, _dir) = setup_vm("instinct-off", ParityMode::Off);
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let ctrl = vm.instantiate(wpc_cls, "PC").unwrap();
    let f = vm.find_function(crate::second_wind::NOTIFY_INSTINCT_SKILL_ACTION).unwrap();

    let w0 = vm.space.heap.committed_writes();
    for action in [0u8, 1, 3, 4, 5, 10] {
        assert_eq!(vm.call(f, Some(ctrl), vec![Value::Byte(action)]).unwrap().ret, Value::None);
    }
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Unified ownership: `crate::second_wind` owns `NotifyInstinctSkillAction` in Off mode (full `ISA_KilledEnemy`
    // rule). Non-kill actions (including `ISA_FriendWentDown` == 10) return immediately without requiring kill-skill
    // fields; action 2 (`ISA_KilledEnemy`) enters kill-skill preflight and refuses write-free on this minimal fixture
    // (proving it is not a no-op).
    let err = vm.call(f, Some(ctrl), vec![Value::Byte(2)]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected second_wind strict preflight error, got {err:?}");
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // ParityMode::Reference keeps the unconditional no-op unchanged!
    let (mut vm_ref, _dir_ref) = setup_vm("instinct-ref", ParityMode::Reference);
    let wpc_ref = vm_ref.find_class("WillowGame.WillowPlayerController").unwrap();
    let ctrl_ref = vm_ref.instantiate(wpc_ref, "PC").unwrap();
    let f_ref = vm_ref.find_function(crate::second_wind::NOTIFY_INSTINCT_SKILL_ACTION).unwrap();
    assert_eq!(vm_ref.call(f_ref, Some(ctrl_ref), vec![Value::Byte(2)]).unwrap().ret, Value::None);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 7: PlayerEventProviderDefinition.OnPlayerEvent (§7 item 7 + Sol r1 #2 + Sol r2 #3 two-output routing)
// ---------------------------------------------------------------------------------------------------------------

fn pack_range(vm: &Vm, sid: StructId, start: u16, len: u16) -> Value {
    let zero = vm.space.classes.zero_value(&PropKind::Struct(sid));
    let raw = ((u32::from(start) << 16) | u32::from(len)) as i32;
    struct_set_fields(vm, &zero, &[("ArrayIndexAndLength", Value::Int(raw))], "t").unwrap()
}

fn make_two_output_bpd(vm: &mut Vm, def_path: &str, var0_type: u8, var1_type: u8) -> ObjRef {
    let def = vm.defs.find(&mut vm.space, &ObjectPath::parse(def_path).unwrap()).unwrap().unwrap();
    let beh19 = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Beh19Def").unwrap()).unwrap().unwrap();
    let beh20 = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Beh20Def").unwrap()).unwrap().unwrap();

    let packed_sid = vm.space.classes.struct_by_path("GearboxFramework.BehaviorProviderDefinition.BehaviorPackedRange").unwrap();
    let p_seqs = prop(vm, def, "BehaviorSequences");
    let PropKind::Array(seq_k) = &vm.space.classes.decl(p_seqs).unwrap().kind else { panic!() };
    let seq0 = vm.space.classes.zero_value(seq_k);

    // VariableData: [0: InstigatorVar (var0_type), 1: OtherVar (var1_type)]
    let (_, vd_decl) = struct_get(vm, &seq0, "VariableData", "t").unwrap();
    let PropKind::Array(var_k) = &vd_decl.kind else { panic!() };
    let v_zero = vm.space.classes.zero_value(var_k);
    let n_v0 = vm.space.names.intern("InstigatorVar");
    let n_v1 = vm.space.names.intern("OtherVar");
    let v0 = struct_set_fields(vm, &v_zero, &[("Name", Value::Name(n_v0)), ("Type", Value::Byte(var0_type))], "t").unwrap();
    let v1 = struct_set_fields(vm, &v_zero, &[("Name", Value::Name(n_v1)), ("Type", Value::Byte(var1_type))], "t").unwrap();

    // ConsolidatedOutputLinkData: link 0 -> (LinkId=19, beh 0), link 1 -> (LinkId=20, beh 1)
    let (_, ol_decl) = struct_get(vm, &seq0, "ConsolidatedOutputLinkData", "t").unwrap();
    let PropKind::Array(ol_k) = &ol_decl.kind else { panic!() };
    let ol_zero = vm.space.classes.zero_value(ol_k);
    let link19 = struct_set_fields(
        vm,
        &ol_zero,
        &[("LinkIdAndLinkedBehavior", Value::Int(((19u32 << 24) | 0u32) as i32)), ("ActivateDelay", Value::Float(0.0))],
        "t",
    )
    .unwrap();
    let link20 = struct_set_fields(
        vm,
        &ol_zero,
        &[("LinkIdAndLinkedBehavior", Value::Int(((20u32 << 24) | 1u32) as i32)), ("ActivateDelay", Value::Float(0.0))],
        "t",
    )
    .unwrap();

    // ConsolidatedVariableLinkData: conn 0 -> var 0, conn 1 -> var 1 (BVARLINK_Output == 3)
    let (_, vl_decl) = struct_get(vm, &seq0, "ConsolidatedVariableLinkData", "t").unwrap();
    let PropKind::Array(vl_k) = &vl_decl.kind else { panic!() };
    let vl_zero = vm.space.classes.zero_value(vl_k);
    let n_inst = vm.space.names.intern("Instigator");
    let n_oth = vm.space.names.intern("Other");
    let vl0 = struct_set_fields(
        vm,
        &vl_zero,
        &[
            ("PropertyName", Value::Name(n_inst)),
            ("VariableLinkType", Value::Byte(3)),
            ("ConnectionIndex", Value::Int(0)),
            ("LinkedVariables", pack_range(vm, packed_sid, 0, 1)),
        ],
        "t",
    )
    .unwrap();
    let vl1 = struct_set_fields(
        vm,
        &vl_zero,
        &[
            ("PropertyName", Value::Name(n_oth)),
            ("VariableLinkType", Value::Byte(3)),
            ("ConnectionIndex", Value::Int(1)),
            ("LinkedVariables", pack_range(vm, packed_sid, 1, 1)),
        ],
        "t",
    )
    .unwrap();

    // EventData2: OnPlayerEvent with OutputLinks=(0, 2) and OutputVariables=(0, 2)
    let (_, ed_decl) = struct_get(vm, &seq0, "EventData2", "t").unwrap();
    let PropKind::Array(ed_k) = &ed_decl.kind else { panic!() };
    let ed_zero = vm.space.classes.zero_value(ed_k);
    let (u0, _) = struct_get(vm, &ed_zero, "UserData", "t").unwrap();
    let n_ev = vm.space.names.intern("OnPlayerEvent");
    let user = struct_set_fields(vm, u0, &[("EventName", Value::Name(n_ev)), ("bEnabled", Value::Bool(true))], "t").unwrap();
    let ev = struct_set_fields(
        vm,
        &ed_zero,
        &[
            ("UserData", user),
            ("OutputLinks", pack_range(vm, packed_sid, 0, 2)),
            ("OutputVariables", pack_range(vm, packed_sid, 0, 2)),
        ],
        "t",
    )
    .unwrap();

    // BehaviorData2: [beh19, beh20]
    let (_, bd_decl) = struct_get(vm, &seq0, "BehaviorData2", "t").unwrap();
    let PropKind::Array(bd_k) = &bd_decl.kind else { panic!() };
    let bd_zero = vm.space.classes.zero_value(bd_k);
    let b0 = struct_set_fields(vm, &bd_zero, &[("Behavior", Value::Object(Some(beh19)))], "t").unwrap();
    let b1 = struct_set_fields(vm, &bd_zero, &[("Behavior", Value::Object(Some(beh20)))], "t").unwrap();

    let n_seq = vm.space.names.intern("DownSeq");
    let seq = struct_set_fields(
        vm,
        &seq0,
        &[
            ("BehaviorSequenceName", Value::Name(n_seq)),
            ("bEnabledOnSpawn", Value::Bool(true)),
            ("VariableData", Value::array(vec![v0, v1])),
            ("ConsolidatedOutputLinkData", Value::array(vec![link19, link20])),
            ("ConsolidatedVariableLinkData", Value::array(vec![vl0, vl1])),
            ("ConsolidatedLinkedVariables", Value::array(vec![Value::Int(0), Value::Int(1)])),
            ("EventData2", Value::array(vec![ev])),
            ("BehaviorData2", Value::array(vec![b0, b1])),
        ],
        "t",
    )
    .unwrap();
    set_prop(vm, def, "BehaviorSequences", Value::array(vec![seq]));
    def
}

#[test]
fn on_player_event_guards_two_output_dispatch_and_write_free_refusal() {
    let (mut vm, _dir) = setup_vm("player-event", ParityMode::Off);
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let pepd_cls = vm.find_class("WillowGame.PlayerEventProviderDefinition").unwrap();
    let bk_cls = vm.find_class("GearboxFramework.BehaviorKernel").unwrap();
    let pepd = vm.instantiate(pepd_cls, "PlayerEvents").unwrap();
    let bk_obj = vm.instantiate(bk_cls, "Kernel").unwrap();
    let consumer = vm.instantiate(actor_cls, "Consumer").unwrap();
    let instigator = vm.instantiate(actor_cls, "Instigator").unwrap();
    let other = vm.instantiate(actor_cls, "Other").unwrap();
    let f_ev = vm.find_function(ON_PLAYER_EVENT).unwrap();

    let h_sid = vm.space.classes.struct_by_path("GearboxFramework.BehaviorConsumerHandle").unwrap();
    let h_zero = vm.space.classes.zero_value(&PropKind::Struct(h_sid));

    // PR #881 r1 finding 2: Wrong struct type passed as TheConsumerHandle -> Script error!
    let wrong_sid = vm.space.classes.struct_by_path("WillowGame.WrongHandleStruct").unwrap();
    let wrong_h = vm.space.classes.zero_value(&PropKind::Struct(wrong_sid));
    assert!(matches!(
        vm.call(f_ev, Some(pepd), vec![wrong_h, Value::Byte(19)]).unwrap_err(),
        VmError::Script { .. }
    ));

    // Guard 1: BehaviorProviderDefinition == None -> exact no-op.
    assert_eq!(vm.call(f_ev, Some(pepd), vec![h_zero.clone(), Value::Byte(19)]).unwrap().ret, Value::None);

    // PR #881 r1 finding 2: Guard 2 (provider residency) runs BEFORE missing-kernel / PID guards!
    let cold_prov = lazy_ref(&mut vm, "WillowGame.HoldColdController");
    set_prop(&mut vm, pepd, "BehaviorProviderDefinition", Value::Object(Some(cold_prov)));
    let l0 = vm.defs.load_transitions();
    expect_not_yet(vm.call(f_ev, Some(pepd), vec![h_zero.clone(), Value::Byte(19)]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.defs.load_transitions(), l0, "unloaded provider must refuse BEFORE missing-kernel check, zero loads");

    // Guard 3: Missing BehaviorKernel -> exact no-op once provider is resident.
    let good_bpd = make_two_output_bpd(&mut vm, "GearboxFramework.GoodBpdDef", 5, 5); // both BVAR_Object
    set_prop(&mut vm, pepd, "BehaviorProviderDefinition", Value::Object(Some(good_bpd)));
    assert_eq!(vm.call(f_ev, Some(pepd), vec![h_zero.clone(), Value::Byte(19)]).unwrap().ret, Value::None);

    // Install BehaviorKernel pack and register consumer + providers.
    kernel_natives::Pack.register(&mut vm).unwrap();
    let f_reg = vm.find_function("GearboxFramework.BehaviorKernel.RegisterBehaviorConsumer").unwrap();
    let f_init = vm.find_function("GearboxFramework.BehaviorKernel.IntializeBehaviorProviderForConsumer").unwrap();

    // Guard 4: Inactive PID and crate-owned PID without an active kernel consumer -> inactive no-op (PR #881 r1 #2).
    let h_inactive = struct_set_fields(&vm, &h_zero, &[("PID", Value::Int(999))], "t").unwrap();
    assert_eq!(vm.call(f_ev, Some(pepd), vec![h_inactive, Value::Byte(19)]).unwrap().ret, Value::None);
    let crate_pid = kernel_natives::allocate(&mut vm, "test-crate", 100).unwrap();
    let h_crate = struct_set_fields(&vm, &h_zero, &[("PID", Value::Int(crate_pid))], "t").unwrap();
    assert_eq!(vm.call(f_ev, Some(pepd), vec![h_crate, Value::Byte(19)]).unwrap().ret, Value::None);

    let handle_val = vm.call(f_reg, Some(bk_obj), vec![Value::Object(Some(consumer))]).unwrap().ret;
    let pid = kernel_natives::consumer_pid(&vm, &handle_val).unwrap();

    // Sol r1 #2 & Sol r2 #3: Two-output fixture proving ONLY the selected EventOutput fires + both object vars bind!
    vm.call(f_init, Some(bk_obj), vec![handle_val.clone(), Value::Object(Some(good_bpd))]).unwrap();
    let good_path = stock_path(&vm, good_bpd).unwrap();
    let fired_19 = Rc::new(Cell::new(0u32));
    let fired_20 = Rc::new(Cell::new(0u32));
    let f19 = fired_19.clone();
    let f20 = fired_20.clone();
    kernel_natives::with_provider(&mut vm, pid, &good_path, |_vm, p| {
        p.handle(
            "GearboxFramework.Behavior_ToyOut19",
            Handler::Run(Rc::new(move |_, _, _, _| {
                f19.set(f19.get() + 1);
                Ok(Vec::new())
            })),
        );
        p.handle(
            "GearboxFramework.Behavior_ToyOut20",
            Handler::Run(Rc::new(move |_, _, _, _| {
                f20.set(f20.get() + 1);
                Ok(Vec::new())
            })),
        );
    })
    .unwrap()
    .unwrap();

    set_prop(&mut vm, pepd, "BehaviorProviderDefinition", Value::Object(Some(good_bpd)));

    // PR #881 r1 finding 1: Absent EventOutput (99) must NOT increment trigger_count or mutate bindings!
    vm.call(
        f_ev,
        Some(pepd),
        vec![handle_val.clone(), Value::Byte(99), Value::Object(Some(instigator)), Value::Object(Some(other))],
    )
    .unwrap();
    assert_eq!(fired_19.get(), 0);
    assert_eq!(fired_20.get(), 0);
    let (absent_count, absent_v0, absent_v1) = kernel_natives::with_provider(&mut vm, pid, &good_path, |_vm, p| {
        let vars = p.variables("DownSeq");
        (p.event_trigger_count("OnPlayerEvent"), vars[0].live, vars[1].live)
    })
    .unwrap()
    .unwrap();
    assert_eq!(absent_count, 0, "absent EventOutput must leave trigger_count unchanged");
    assert_eq!(absent_v0, None, "absent EventOutput must leave var 0 unbound");
    assert_eq!(absent_v1, None, "absent EventOutput must leave var 1 unbound");

    // Firing EventOutput 19 fires ONLY Behavior_ToyOut19 and binds both Instigator and Other.
    vm.call(
        f_ev,
        Some(pepd),
        vec![handle_val.clone(), Value::Byte(19), Value::Object(Some(instigator)), Value::Object(Some(other))],
    )
    .unwrap();
    assert_eq!(fired_19.get(), 1, "EventOutput 19 must fire Behavior_ToyOut19");
    assert_eq!(fired_20.get(), 0, "EventOutput 19 must NOT fire Behavior_ToyOut20");
    let (count, v0_live, v1_live) = kernel_natives::with_provider(&mut vm, pid, &good_path, |_vm, p| {
        let vars = p.variables("DownSeq");
        (p.event_trigger_count("OnPlayerEvent"), vars[0].live, vars[1].live)
    })
    .unwrap()
    .unwrap();
    assert_eq!(count, 1);
    assert_eq!(v0_live, Some(instigator), "connection 0 bound Instigator");
    assert_eq!(v1_live, Some(other), "connection 1 bound Other");

    // Firing EventOutput 20 fires ONLY Behavior_ToyOut20!
    vm.call(f_ev, Some(pepd), vec![handle_val.clone(), Value::Byte(20)]).unwrap();
    assert_eq!(fired_19.get(), 1, "EventOutput 20 must NOT fire Behavior_ToyOut19");
    assert_eq!(fired_20.get(), 1, "EventOutput 20 must fire Behavior_ToyOut20");

    // PR #881 r1 finding 1: Two separate OnPlayerEvent entries — entry 0 (LinkId=19, Object var) and entry 1
    // (LinkId=20, Kismet var): firing 19 SUCCEEDS without being blocked by entry 1's Kismet output; firing 20
    // refuses write-free (NotRead) without mutating trigger counts!
    let split_bpd = {
        let def = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.SplitBpdDef").unwrap()).unwrap().unwrap();
        let beh19 = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Beh19Def").unwrap()).unwrap().unwrap();
        let beh20 = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.Beh20Def").unwrap()).unwrap().unwrap();
        let packed_sid = vm.space.classes.struct_by_path("GearboxFramework.BehaviorProviderDefinition.BehaviorPackedRange").unwrap();
        let p_seqs = prop(&vm, def, "BehaviorSequences");
        let PropKind::Array(seq_k) = &vm.space.classes.decl(p_seqs).unwrap().kind else { panic!() };
        let seq0 = vm.space.classes.zero_value(seq_k);
        let (_, vd_decl) = struct_get(&vm, &seq0, "VariableData", "t").unwrap();
        let PropKind::Array(var_k) = &vd_decl.kind else { panic!() };
        let v_zero = vm.space.classes.zero_value(var_k);
        let n_v0 = vm.space.names.intern("ObjVar");
        let n_v1 = vm.space.names.intern("KismetVar");
        let v0 = struct_set_fields(&vm, &v_zero, &[("Name", Value::Name(n_v0)), ("Type", Value::Byte(5))], "t").unwrap();
        let v1 = struct_set_fields(&vm, &v_zero, &[("Name", Value::Name(n_v1)), ("Type", Value::Byte(6))], "t").unwrap();
        let (_, ol_decl) = struct_get(&vm, &seq0, "ConsolidatedOutputLinkData", "t").unwrap();
        let PropKind::Array(ol_k) = &ol_decl.kind else { panic!() };
        let ol_zero = vm.space.classes.zero_value(ol_k);
        let link19 = struct_set_fields(&vm, &ol_zero, &[("LinkIdAndLinkedBehavior", Value::Int((19u32 << 24) as i32))], "t").unwrap();
        let link20 = struct_set_fields(&vm, &ol_zero, &[("LinkIdAndLinkedBehavior", Value::Int(((20u32 << 24) | 1u32) as i32))], "t").unwrap();
        let (_, vl_decl) = struct_get(&vm, &seq0, "ConsolidatedVariableLinkData", "t").unwrap();
        let PropKind::Array(vl_k) = &vl_decl.kind else { panic!() };
        let vl_zero = vm.space.classes.zero_value(vl_k);
        let vl0 = struct_set_fields(&vm, &vl_zero, &[("VariableLinkType", Value::Byte(3)), ("ConnectionIndex", Value::Int(0)), ("LinkedVariables", pack_range(&vm, packed_sid, 0, 1))], "t").unwrap();
        let vl1 = struct_set_fields(&vm, &vl_zero, &[("VariableLinkType", Value::Byte(3)), ("ConnectionIndex", Value::Int(0)), ("LinkedVariables", pack_range(&vm, packed_sid, 1, 1))], "t").unwrap();
        let (_, ed_decl) = struct_get(&vm, &seq0, "EventData2", "t").unwrap();
        let PropKind::Array(ed_k) = &ed_decl.kind else { panic!() };
        let ed_zero = vm.space.classes.zero_value(ed_k);
        let (u0, _) = struct_get(&vm, &ed_zero, "UserData", "t").unwrap();
        let n_ev = vm.space.names.intern("OnPlayerEvent");
        let user = struct_set_fields(&vm, u0, &[("EventName", Value::Name(n_ev)), ("bEnabled", Value::Bool(true))], "t").unwrap();
        let ev19 = struct_set_fields(&vm, &ed_zero, &[("UserData", user.clone()), ("OutputLinks", pack_range(&vm, packed_sid, 0, 1)), ("OutputVariables", pack_range(&vm, packed_sid, 0, 1))], "t").unwrap();
        let ev20 = struct_set_fields(&vm, &ed_zero, &[("UserData", user), ("OutputLinks", pack_range(&vm, packed_sid, 1, 1)), ("OutputVariables", pack_range(&vm, packed_sid, 1, 1))], "t").unwrap();
        let (_, bd_decl) = struct_get(&vm, &seq0, "BehaviorData2", "t").unwrap();
        let PropKind::Array(bd_k) = &bd_decl.kind else { panic!() };
        let bd_zero = vm.space.classes.zero_value(bd_k);
        let b0 = struct_set_fields(&vm, &bd_zero, &[("Behavior", Value::Object(Some(beh19)))], "t").unwrap();
        let b1 = struct_set_fields(&vm, &bd_zero, &[("Behavior", Value::Object(Some(beh20)))], "t").unwrap();
        let n_seq = vm.space.names.intern("SplitSeq");
        let seq = struct_set_fields(
            &vm,
            &seq0,
            &[
                ("BehaviorSequenceName", Value::Name(n_seq)),
                ("bEnabledOnSpawn", Value::Bool(true)),
                ("VariableData", Value::array(vec![v0, v1])),
                ("ConsolidatedOutputLinkData", Value::array(vec![link19, link20])),
                ("ConsolidatedVariableLinkData", Value::array(vec![vl0, vl1])),
                ("ConsolidatedLinkedVariables", Value::array(vec![Value::Int(0), Value::Int(1)])),
                ("EventData2", Value::array(vec![ev19, ev20])),
                ("BehaviorData2", Value::array(vec![b0, b1])),
            ],
            "t",
        )
        .unwrap();
        set_prop(&mut vm, def, "BehaviorSequences", Value::array(vec![seq]));
        def
    };
    vm.call(f_init, Some(bk_obj), vec![handle_val.clone(), Value::Object(Some(split_bpd))]).unwrap();
    let split_path = stock_path(&vm, split_bpd).unwrap();
    kernel_natives::with_provider(&mut vm, pid, &split_path, |_vm, p| {
        p.handle("GearboxFramework.Behavior_ToyOut19", Handler::Run(Rc::new(|_, _, _, _| Ok(Vec::new()))));
    })
    .unwrap()
    .unwrap();
    set_prop(&mut vm, pepd, "BehaviorProviderDefinition", Value::Object(Some(split_bpd)));
    // EventOutput 19 succeeds despite entry 1 (EventOutput 20) targeting Kismet!
    vm.call(f_ev, Some(pepd), vec![handle_val.clone(), Value::Byte(19), Value::Object(Some(instigator))]).unwrap();
    let (split_count_after_19, split_v0) = kernel_natives::with_provider(&mut vm, pid, &split_path, |_vm, p| {
        (p.event_trigger_count("OnPlayerEvent"), p.variables("SplitSeq")[0].live)
    })
    .unwrap()
    .unwrap();
    assert_eq!(split_count_after_19, 1);
    assert_eq!(split_v0, Some(instigator));
    // EventOutput 20 refuses write-free (NotRead) without incrementing trigger count!
    expect_not_yet(
        vm.call(f_ev, Some(pepd), vec![handle_val.clone(), Value::Byte(20), Value::Object(Some(other))]).unwrap_err(),
        Missing::NotRead,
    );
    let split_count_after_20 = kernel_natives::with_provider(&mut vm, pid, &split_path, |_vm, p| {
        p.event_trigger_count("OnPlayerEvent")
    })
    .unwrap()
    .unwrap();
    assert_eq!(split_count_after_20, 1, "refused EventOutput 20 must not increment trigger_count");

    // Sol r1 #2: Write-free refusal when output link targets BVAR_NamedKismetVariable (6):
    // trigger_count stays 0, var 0 stays None, and zero writes happen!
    let bad_bpd = make_two_output_bpd(&mut vm, "GearboxFramework.BadBpdDef", 5, 6);
    vm.call(f_init, Some(bk_obj), vec![handle_val.clone(), Value::Object(Some(bad_bpd))]).unwrap();
    set_prop(&mut vm, pepd, "BehaviorProviderDefinition", Value::Object(Some(bad_bpd)));
    let w_before = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(
            f_ev,
            Some(pepd),
            vec![handle_val, Value::Byte(19), Value::Object(Some(instigator)), Value::Object(Some(other))],
        )
        .unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w_before, "payload preflight refusal must write nothing");
    let bad_path = stock_path(&vm, bad_bpd).unwrap();
    let (bad_count, bad_v0) = kernel_natives::with_provider(&mut vm, pid, &bad_path, |_vm, p| {
        (p.event_trigger_count("OnPlayerEvent"), p.variables("DownSeq")[0].live)
    })
    .unwrap()
    .unwrap();
    assert_eq!(bad_count, 0, "check_payload_for_link must refuse BEFORE incrementing trigger_count");
    assert_eq!(bad_v0, None, "check_payload_for_link must refuse BEFORE binding earlier object variables");
}

// ---------------------------------------------------------------------------------------------------------------
// Test 8: WillowBaseStats.IncrementIntStat strict R2 (§7 item 8 + Sol r1 #4)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn increment_int_stat_strict_r2() {
    let (mut vm, _dir) = setup_vm("inc-stat", ParityMode::Off);
    let base_cls = vm.find_class("WillowGame.WillowBaseStats").unwrap();
    let player_cls = vm.find_class("WillowGame.WillowPlayerStats").unwrap();
    let base = vm.instantiate(base_cls, "BaseStats").unwrap();
    let player = vm.instantiate(player_cls, "PlayerStats").unwrap();
    let f = vm.find_function(INCREMENT_INT_STAT).unwrap();
    let stat = vm.space.names.intern("STAT_PLAYER_SECOND_WIND");

    for enabled in [false, true] {
        if enabled {
            enable_headless_presentation(&mut vm).unwrap();
        }
        let n_player = expect_not_yet(
            vm.call(f, Some(player), vec![Value::Name(stat), Value::Int(1)]).unwrap_err(),
            Missing::NotRead,
        );
        assert!(n_player.what.contains("WillowPlayerStats.IncrementIntStat"));

        let n_base = expect_not_yet(
            vm.call(f, Some(base), vec![Value::Name(stat)]).unwrap_err(),
            Missing::NotRead,
        );
        assert!(n_base.what.contains("WillowBaseStats.IncrementIntStat"));
    }

    let cold = lazy_ref(&mut vm, "WillowGame.HoldColdBaseStats");
    let l0 = vm.defs.load_transitions();
    expect_not_yet(vm.call(f, Some(cold), vec![Value::Name(stat)]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.defs.load_transitions(), l0);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 9: Screen-particle & component setters (§7 item 9 + Sol r1 #3 + Sol r2 #2 SetAbsolute ordinary/unloaded owner)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn screen_particle_and_component_setters_r3() {
    let (mut vm, _dir) = setup_vm("psc-setters", ParityMode::Off);
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let prim_cls = vm.find_class("Engine.PrimitiveComponent").unwrap();
    let psc_cls = vm.find_class("Engine.ParticleSystemComponent").unwrap();
    let psys_cls = vm.find_class("Engine.ParticleSystem").unwrap();
    let mat_cls = vm.find_class("Engine.MaterialInstanceConstant").unwrap();
    let tex_cls = vm.find_class("Engine.Texture2D").unwrap();

    let ordinary_owner = vm.instantiate(actor_cls, "OrdinaryOwner").unwrap();
    let static_owner = vm.instantiate(actor_cls, "StaticOwner").unwrap();
    set_prop(&mut vm, static_owner, "bStatic", Value::Bool(true));
    let cold_owner = lazy_ref(&mut vm, "Engine.HoldColdOwner");

    let prim = vm.instantiate(prim_cls, "Prim").unwrap();
    let psc = vm.instantiate(psc_cls, "Psc").unwrap();
    let other_tpl = vm.instantiate(psys_cls, "Part_Other").unwrap();
    let mat1 = vm.instantiate(mat_cls, "Mat1").unwrap();
    let mat2 = vm.instantiate(mat_cls, "Mat2").unwrap();
    let not_mat = vm.instantiate(tex_cls, "Tex").unwrap();

    let f_tick = vm.find_function(SET_TICK_GROUP).unwrap();
    let f_abs = vm.find_function(SET_ABSOLUTE).unwrap();
    let f_only = vm.find_function(SET_ONLY_OWNER_SEE).unwrap();
    let f_ign = vm.find_function(SET_IGNORE_OWNER_HIDDEN).unwrap();
    let f_dpg = vm.find_function(SET_DEPTH_PRIORITY_GROUP).unwrap();
    let f_fg = vm.find_function(SET_IN_WORLD_FOREGROUND).unwrap();
    let f_mat = vm.find_function(SET_MATERIAL_PARAMETER).unwrap();
    let f_flt = vm.find_function(SET_FLOAT_PARAMETER).unwrap();

    // 9.1 ActorComponent.SetTickGroup: full native parity without HeadlessPresentation.
    vm.call(f_tick, Some(prim), vec![Value::Byte(3)]).unwrap();
    assert_eq!(get_prop(&vm, prim, "TickGroup"), Value::Byte(3));

    // 9.2 PrimitiveComponent.SetAbsolute:
    // (a) Unowned & unattached -> full native parity without HeadlessPresentation; omitted args keep current values.
    set_prop(&mut vm, prim, "AbsoluteRotation", Value::Bool(true));
    vm.call(f_abs, Some(prim), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(&vm, prim, "AbsoluteTranslation"), Value::Bool(true));
    assert_eq!(get_prop(&vm, prim, "AbsoluteRotation"), Value::Bool(true));
    assert_eq!(get_prop(&vm, prim, "AbsoluteScale"), Value::Bool(false));
    assert_eq!(get_prop(&vm, prim, "bNeedsUpdateTransform"), Value::Bool(true));

    // (b) Sol r2 #2: Ordinary owner (!bStatic && !bTickIsDisabled) -> succeeds WITHOUT R3 and WITHOUT headless log!
    set_prop(&mut vm, prim, "Owner", Value::Object(Some(ordinary_owner)));
    set_prop(&mut vm, prim, "bNeedsUpdateTransform", Value::Bool(false));
    let log_ord = vm.log.len();
    vm.call(f_abs, Some(prim), vec![Value::Bool(false), Value::Bool(false), Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(&vm, prim, "AbsoluteTranslation"), Value::Bool(false));
    assert_eq!(get_prop(&vm, prim, "AbsoluteScale"), Value::Bool(true));
    assert_eq!(get_prop(&vm, prim, "bNeedsUpdateTransform"), Value::Bool(true));
    assert_eq!(vm.log.len(), log_ord, "ordinary owner must NOT trigger headless R3 bypass");

    // (c) Sol r2 #2: Unloaded owner -> NotRead with HeadlessPresentation OFF (zero loads, zero writes).
    set_prop(&mut vm, prim, "Owner", Value::Object(Some(cold_owner)));
    let l_abs = vm.defs.load_transitions();
    let w_abs_cold = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_abs, Some(prim), vec![Value::Bool(true)]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.defs.load_transitions(), l_abs);
    assert_eq!(vm.space.heap.committed_writes(), w_abs_cold);

    // (d) Static owner (triggers refresh) + HeadlessPresentation OFF -> NotPorted, zero writes!
    set_prop(&mut vm, prim, "Owner", Value::Object(Some(static_owner)));
    set_prop(&mut vm, prim, "bNeedsUpdateTransform", Value::Bool(false));
    let w_abs = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_abs, Some(prim), vec![Value::Bool(true), Value::Bool(true), Value::Bool(false)]).unwrap_err(),
        Missing::NotPorted,
    );
    assert_eq!(vm.space.heap.committed_writes(), w_abs);

    // (e) Attached ownerless (triggers refresh) + HeadlessPresentation OFF -> NotPorted, zero writes!
    let prim_att = vm.instantiate(prim_cls, "PrimAtt").unwrap();
    set_prop(&mut vm, prim_att, "bAttached", Value::Bool(true));
    let w_att = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_abs, Some(prim_att), vec![Value::Bool(true)]).unwrap_err(), Missing::NotPorted);
    assert_eq!(vm.space.heap.committed_writes(), w_att);

    // 9.3 Four R3 PrimitiveComponent setters: OFF -> NotPorted (bad args still Script error first!).
    assert!(matches!(vm.call(f_only, Some(prim), vec![Value::Int(1)]).unwrap_err(), VmError::Script { .. }));
    let w_r3 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_only, Some(prim), vec![Value::Bool(true)]).unwrap_err(), Missing::NotPorted);
    expect_not_yet(vm.call(f_ign, Some(prim), vec![Value::Bool(true)]).unwrap_err(), Missing::NotPorted);
    expect_not_yet(vm.call(f_dpg, Some(prim), vec![Value::Byte(2)]).unwrap_err(), Missing::NotPorted);
    expect_not_yet(vm.call(f_fg, Some(prim), vec![Value::Bool(true)]).unwrap_err(), Missing::NotPorted);
    assert_eq!(vm.space.heap.committed_writes(), w_r3);

    // 9.4 SetMaterialParameter: full native parity without HeadlessPresentation.
    let n_none = vm.space.names.intern("None");
    let n_mat = vm.space.names.intern("ScreenMat");
    let w_m0 = vm.space.heap.committed_writes();
    vm.call(f_mat, Some(psc), vec![Value::Name(n_none), Value::Object(Some(mat1))]).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w_m0, "None name writes nothing");
    assert!(matches!(
        vm.call(f_mat, Some(psc), vec![Value::Name(n_mat), Value::Object(Some(not_mat))]).unwrap_err(),
        VmError::Script { .. }
    ));

    vm.call(f_mat, Some(psc), vec![Value::Name(n_mat), Value::Object(Some(mat1))]).unwrap();
    assert_eq!(get_prop(&vm, psc, "bIsViewRelevanceDirty"), Value::Bool(true));
    vm.call(f_mat, Some(psc), vec![Value::Name(n_mat), Value::Object(Some(mat1))]).unwrap();
    assert_eq!(get_prop(&vm, psc, "bIsViewRelevanceDirty"), Value::Bool(false));
    vm.call(f_mat, Some(psc), vec![Value::Name(n_mat), Value::Object(Some(mat2))]).unwrap();
    assert_eq!(get_prop(&vm, psc, "bIsViewRelevanceDirty"), Value::Bool(true));

    // 9.5 SetFloatParameter: normal template -> full parity; cold Part_DownState_Screen -> load-free R3 check!
    let n_life = vm.space.names.intern("Lifetime");
    set_prop(&mut vm, psc, "Template", Value::Object(Some(other_tpl)));
    vm.call(f_flt, Some(psc), vec![Value::Name(n_life), Value::Float(12.5)]).unwrap();
    assert_eq!(
        s_float(&vm, &get_prop(&vm, psc, "InstanceParameters").elements().unwrap()[1], "Scalar", "t").unwrap(),
        12.5
    );

    let cold_down = lazy_ref(&mut vm, "Engine.HoldDownState");
    set_prop(&mut vm, psc, "Template", Value::Object(Some(cold_down)));
    let l0 = vm.defs.load_transitions();
    let w_f0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_flt, Some(psc), vec![Value::Name(n_life), Value::Float(15.0)]).unwrap_err(),
        Missing::NotPorted,
    );
    assert_eq!(vm.defs.load_transitions(), l0, "Part_DownState_Screen classification must be load-free");
    assert_eq!(vm.space.heap.committed_writes(), w_f0);

    // Enable HeadlessPresentation:
    enable_headless_presentation(&mut vm).unwrap();

    // Sol r2 #2: Unloaded owner on SetAbsolute STILL returns NotRead even with HeadlessPresentation ON!
    set_prop(&mut vm, prim, "Owner", Value::Object(Some(cold_owner)));
    expect_not_yet(vm.call(f_abs, Some(prim), vec![Value::Bool(true)]).unwrap_err(), Missing::NotRead);

    // Ordinary owner on SetAbsolute still succeeds with NO headless log!
    set_prop(&mut vm, prim, "Owner", Value::Object(Some(ordinary_owner)));
    let log_ord2 = vm.log.len();
    vm.call(f_abs, Some(prim), vec![Value::Bool(true), Value::Bool(false), Value::Bool(true)]).unwrap();
    assert_eq!(vm.log.len(), log_ord2, "ordinary owner does not log headless bypass");

    // Static owner & attached ownerless on SetAbsolute NOW commit + log!
    set_prop(&mut vm, prim, "Owner", Value::Object(Some(static_owner)));
    vm.call(f_abs, Some(prim), vec![Value::Bool(true), Value::Bool(true), Value::Bool(false)]).unwrap();
    assert_eq!(get_prop(&vm, prim, "AbsoluteRotation"), Value::Bool(true));
    assert_eq!(get_prop(&vm, prim, "AbsoluteScale"), Value::Bool(false));
    assert_eq!(get_prop(&vm, prim, "bNeedsUpdateTransform"), Value::Bool(true));
    assert!(vm.log.iter().any(|l| l == SET_ABSOLUTE_HEADLESS_LINE));
    vm.call(f_abs, Some(prim_att), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(&vm, prim_att, "AbsoluteTranslation"), Value::Bool(true));

    // Four R3 setters commit + log!
    vm.call(f_only, Some(prim), vec![Value::Bool(true)]).unwrap();
    vm.call(f_ign, Some(prim), vec![Value::Bool(true)]).unwrap();
    vm.call(f_dpg, Some(prim), vec![Value::Byte(2)]).unwrap();
    vm.call(f_fg, Some(prim), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(&vm, prim, "bOnlyOwnerSee"), Value::Bool(true));
    assert_eq!(get_prop(&vm, prim, "bIgnoreOwnerHidden"), Value::Bool(true));
    assert_eq!(get_prop(&vm, prim, "DepthPriorityGroup"), Value::Byte(2));
    assert_eq!(get_prop(&vm, prim, "bInWorldForeground"), Value::Bool(true));
    assert!(vm.log.iter().any(|l| l == SET_ONLY_OWNER_SEE_HEADLESS_LINE));
    assert!(vm.log.iter().any(|l| l == SET_IGNORE_OWNER_HIDDEN_HEADLESS_LINE));
    assert!(vm.log.iter().any(|l| l == SET_DEPTH_PRIORITY_GROUP_HEADLESS_LINE));
    assert!(vm.log.iter().any(|l| l == SET_IN_WORLD_FOREGROUND_HEADLESS_LINE));

    // SetFloatParameter on cold Part_DownState_Screen with HeadlessPresentation ON: updates Scalar, zero loads!
    let l1 = vm.defs.load_transitions();
    vm.call(f_flt, Some(psc), vec![Value::Name(n_life), Value::Float(15.0)]).unwrap();
    assert_eq!(vm.defs.load_transitions(), l1, "Part_DownState_Screen headless bypass must stay load-free");
    assert_eq!(
        s_float(&vm, &get_prop(&vm, psc, "InstanceParameters").elements().unwrap()[1], "Scalar", "t").unwrap(),
        15.0
    );
    assert!(vm.log.iter().any(|l| l == SET_FLOAT_DOWN_STATE_HEADLESS_LINE));
}

// ---------------------------------------------------------------------------------------------------------------
// Test 10: Cross-crate wired natives + attach_mesh reuse + Reference invariance
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct TestWorldInfo(ObjRef);

fn test_world_time(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    let svc = vm.service::<TestWorldInfo>().unwrap();
    Ok(Some(svc.borrow().0))
}

#[test]
fn cross_crate_wired_natives_and_pack_coordination() {
    let (mut vm, _dir) = setup_vm("cross-crate", ParityMode::Off);
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let wi_cls = vm.find_class("Engine.WorldInfo").unwrap();
    let ai_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let mti_cls = vm.find_class("GearboxFramework.MindTargetInfo").unwrap();
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let hud_cls = vm.find_class("WillowGame.WillowHUD").unwrap();
    let base_hud_cls = vm.find_class("Engine.HUD").unwrap();
    let movie_cls = vm.find_class("WillowGame.WillowHUDGFxMovie").unwrap();
    let psc_cls = vm.find_class("Engine.ParticleSystemComponent").unwrap();
    let psys_cls = vm.find_class("Engine.ParticleSystem").unwrap();

    // 1. AIComponent.ForceRemoveTarget
    let ai = vm.instantiate(ai_cls, "AI").unwrap();
    let a1 = vm.instantiate(actor_cls, "A1").unwrap();
    let a2 = vm.instantiate(actor_cls, "A2").unwrap();
    let rec = vm.instantiate(mti_cls, "Rec").unwrap();
    set_prop(&mut vm, rec, "Target", Value::Object(Some(a1)));
    set_prop(&mut vm, ai, "Targets", Value::array(vec![Value::Object(Some(rec))]));
    let f_rm = vm.find_function(FORCE_REMOVE_TARGET).unwrap();
    vm.call(f_rm, Some(ai), vec![Value::Object(None)]).unwrap();
    vm.call(f_rm, Some(ai), vec![Value::Object(Some(a2))]).unwrap();
    expect_not_yet(vm.call(f_rm, Some(ai), vec![Value::Object(Some(a1))]).unwrap_err(), Missing::NotRead);

    // 2. PlayUIAkEvent & GetHUDMovie
    let ctrl = vm.instantiate(wpc_cls, "PC").unwrap();
    let f_ak = vm.find_function(PLAY_UI_AK_EVENT).unwrap();
    let f_hud = vm.find_function(GET_HUD_MOVIE).unwrap();
    let cold_ak = lazy_ref(&mut vm, "Engine.HoldDownState");
    let log_before = vm.log.len();
    let loads_before = vm.defs.load_transitions();
    assert_eq!(vm.call(f_ak, Some(ctrl), vec![Value::Object(None)]).unwrap().ret, Value::None);
    assert_eq!(vm.log.len(), log_before);
    // Non-None (including unloaded) AkEvent refuses NotPorted without loading when HeadlessPresentation is OFF.
    expect_not_yet(vm.call(f_ak, Some(ctrl), vec![Value::Object(Some(a1))]).unwrap_err(), Missing::NotPorted);
    expect_not_yet(
        vm.call(f_ak, Some(ctrl), vec![Value::Object(Some(cold_ak))]).unwrap_err(),
        Missing::NotPorted,
    );
    assert_eq!(vm.defs.load_transitions(), loads_before);
    assert_eq!(vm.log.len(), log_before);
    assert_eq!(vm.call(f_hud, Some(ctrl), vec![]).unwrap().ret, Value::Object(None));
    let non_willow_hud = vm.instantiate(base_hud_cls, "PlainHUD").unwrap();
    set_prop(&mut vm, ctrl, "myHUD", Value::Object(Some(non_willow_hud)));
    assert_eq!(vm.call(f_hud, Some(ctrl), vec![]).unwrap().ret, Value::Object(None));
    let whud = vm.instantiate(hud_cls, "WHUD").unwrap();
    let mov = vm.instantiate(movie_cls, "Mov").unwrap();
    set_prop(&mut vm, whud, "HUDMovie", Value::Object(Some(mov)));
    set_prop(&mut vm, ctrl, "myHUD", Value::Object(Some(whud)));
    assert_eq!(vm.call(f_hud, Some(ctrl), vec![]).unwrap().ret, Value::Object(Some(mov)));

    // 3. ParticleSystemComponent.SetTemplate & ActivateSystem (including PR #881 r1 finding 5 guard order!)
    let wi = vm.instantiate(wi_cls, "WI").unwrap();
    set_prop(&mut vm, wi, "TimeSeconds", Value::Float(42.5));
    let psc = vm.instantiate(psc_cls, "Psc").unwrap();
    let tpl = vm.instantiate(psys_cls, "Tpl").unwrap();
    let f_set_tpl = vm.find_function(SET_TEMPLATE_PATH).unwrap();
    let f_act = vm.find_function(ACTIVATE_SYSTEM_PATH).unwrap();
    expect_not_yet(
        vm.call(f_set_tpl, Some(psc), vec![Value::Object(Some(tpl))]).unwrap_err(),
        Missing::LayerAbsent(ow_inventory::attach_mesh::particle_activation::HARNESS_LAYER),
    );
    add_particle_engine_flags(&mut vm, ParticleEngineFlags::SLICE).unwrap();
    vm.add_service(TestWorldInfo(wi)).unwrap();
    vm.add_service(WorldTimeQuery(test_world_time)).unwrap();

    // Finding 5b: Template object (Default__*) and high DetailMode complete WITHOUT a resident Template!
    let tpl_comp = vm.instantiate(psc_cls, "Default__Psc").unwrap();
    let cold_down = lazy_ref(&mut vm, "Engine.HoldDownState");
    set_prop(&mut vm, tpl_comp, "Template", Value::Object(Some(cold_down)));
    let l_act = vm.defs.load_transitions();
    let w_tpl = vm.space.heap.committed_writes();
    vm.call(f_act, Some(tpl_comp), vec![Value::Bool(true)]).unwrap();
    assert_eq!(vm.defs.load_transitions(), l_act, "template object ActivateSystem loads nothing");
    assert_eq!(vm.space.heap.committed_writes(), w_tpl, "template object ActivateSystem writes nothing");

    let hi_detail = vm.instantiate(psc_cls, "HiDetailPsc").unwrap();
    set_prop(&mut vm, hi_detail, "DetailMode", Value::Byte(2)); // > system_detail_mode (0)
    set_prop(&mut vm, hi_detail, "Template", Value::Object(Some(cold_down)));
    vm.call(f_act, Some(hi_detail), vec![Value::Bool(false)]).unwrap();
    assert_eq!(vm.defs.load_transitions(), l_act, "high DetailMode ActivateSystem skips Template resolution");
    assert_eq!(get_prop(&vm, hi_detail, "LastRenderTime"), Value::Float(42.5));

    // Normal SetTemplate + ActivateSystem path.
    vm.call(f_set_tpl, Some(psc), vec![Value::Object(Some(tpl))]).unwrap();
    assert_eq!(get_prop(&vm, psc, "Template"), Value::Object(Some(tpl)));
    vm.call(f_act, Some(psc), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(&vm, psc, "bIsActive"), Value::Bool(true));
    assert_eq!(get_prop(&vm, psc, "bJustAttached"), Value::Bool(true));
    assert_eq!(get_prop(&vm, psc, "LastRenderTime"), Value::Float(42.5));

    // 4. Combat-first -> inventory/mission: ZERO duplicate registration and ZERO shadows!
    vm.audit_native_shadows();
    ow_inventory::attach_mesh::register(&mut vm).unwrap();
    route_controller_helpers(
        &mut vm,
        Rc::new(|_| Ok(Value::Object(None))),
        Rc::new(|_| Ok(Value::None)),
    )
    .unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "combat-first -> inventory + mission must produce zero shadows: {:?}",
        vm.native_shadows()
    );
    assert_eq!(vm.call(f_hud, Some(ctrl), vec![]).unwrap().ret, Value::Object(Some(mov)));

    // 5. With HeadlessPresentation ON, direct controller PlayUIAkEvent logs PLAY_UI_AK_EVENT_HEADLESS_LINE without
    //    loading an unloaded AkEvent (even after route_controller_helpers composed with mission).
    enable_headless_presentation(&mut vm).unwrap();
    let loads_before_ak = vm.defs.load_transitions();
    let log_after_enable = vm.log.len();
    assert_eq!(
        vm.call(f_ak, Some(ctrl), vec![Value::Object(Some(cold_ak))]).unwrap().ret,
        Value::None
    );
    assert_eq!(vm.defs.load_transitions(), loads_before_ak);
    assert_eq!(vm.log.len(), log_after_enable + 1);
    assert_eq!(vm.log[log_after_enable], crate::bleed_natives::PLAY_UI_AK_EVENT_HEADLESS_LINE);
}

/// PR #881 r1 finding 3: Reverse registration order (`inventory -> combat` AND `mission -> combat`) under
/// `vm.audit_native_shadows()` produces ZERO shadows and identical behavior (`SetOwnerNoSee` honors
/// `HeadlessPresentation` and `GetHUDMovie` returns `HUDMovie` on a resident `WillowHUD`), while `Reference` stays
/// unchanged!
#[test]
fn shared_owners_compose_in_reverse_order_with_zero_shadows_and_reference_unchanged() {
    let dir = temp_dir("reverse-order");
    std::fs::write(dir.join("Engine.upk"), build_engine_pkg()).unwrap();
    std::fs::write(dir.join("GearboxFramework.upk"), build_gearbox_pkg()).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), build_willow_pkg()).unwrap();

    // Off mode: register inventory + mission BEFORE ow-combat!
    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).unwrap();
    vm.audit_native_shadows();

    // Inventory & mission register FIRST!
    ow_inventory::attach_mesh::register(&mut vm).unwrap();
    route_controller_helpers(
        &mut vm,
        Rc::new(|_| Ok(Value::Object(None))),
        Rc::new(|_| Ok(Value::None)),
    )
    .unwrap();
    // Combat registers SECOND!
    crate::hit::Pack.register(&mut vm).unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "inventory/mission-first -> combat must produce zero shadows: {:?}",
        vm.native_shadows()
    );

    // Also verify `second_wind` -> `l13_injured_tail` reverse order produces zero shadows.
    let defs_sw = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm_sw = Vm::new(
        ObjectSpace::new(),
        defs_sw,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm_sw).unwrap();
    vm_sw.audit_native_shadows();
    crate::second_wind::register(&mut vm_sw).unwrap();
    register(&mut vm_sw).unwrap();
    assert!(
        vm_sw.native_shadows().is_empty(),
        "second_wind -> l13_injured_tail must produce zero shadows: {:?}",
        vm_sw.native_shadows()
    );

    // Verify GetHUDMovie returns HUDMovie (NOT mission's None stub!) on a resident WillowHUD!
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let hud_cls = vm.find_class("WillowGame.WillowHUD").unwrap();
    let movie_cls = vm.find_class("WillowGame.WillowHUDGFxMovie").unwrap();
    let ctrl = vm.instantiate(wpc_cls, "PC").unwrap();
    let whud = vm.instantiate(hud_cls, "WHUD").unwrap();
    let mov = vm.instantiate(movie_cls, "Mov").unwrap();
    set_prop(&mut vm, whud, "HUDMovie", Value::Object(Some(mov)));
    set_prop(&mut vm, ctrl, "myHUD", Value::Object(Some(whud)));
    let f_hud = vm.find_function(GET_HUD_MOVIE).unwrap();
    assert_eq!(vm.call(f_hud, Some(ctrl), vec![]).unwrap().ret, Value::Object(Some(mov)));

    // Verify SetOwnerNoSee honors HeadlessPresentation ON/OFF identically to combat-first!
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let prim_cls = vm.find_class("Engine.PrimitiveComponent").unwrap();
    let static_owner = vm.instantiate(actor_cls, "StaticOwner").unwrap();
    set_prop(&mut vm, static_owner, "bStatic", Value::Bool(true));
    let prim = vm.instantiate(prim_cls, "Prim").unwrap();
    set_prop(&mut vm, prim, "Owner", Value::Object(Some(static_owner)));
    let f_no_see = vm.find_function(SET_OWNER_NO_SEE_PATH).unwrap();
    expect_not_yet(vm.call(f_no_see, Some(prim), vec![Value::Bool(true)]).unwrap_err(), Missing::NotPorted);
    enable_headless_presentation(&mut vm).unwrap();
    vm.call(f_no_see, Some(prim), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get_prop(&vm, prim, "bOwnerNoSee"), Value::Bool(true));
    assert!(vm.log.iter().any(|l| l == SET_OWNER_NO_SEE_HEADLESS_LINE));

    // Reference mode: mission route + combat pack keeps Reference mission body (`None`) and zero shadows!
    let defs_ref = DefStore::open(dir, IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let mut vm_ref = Vm::new(
        ObjectSpace::new(),
        defs_ref,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Reference,
    )
    .with_stub_policy(StubPolicy::LogAndZero);
    ow_vm::natives_core::register(&mut vm_ref).unwrap();
    vm_ref.audit_native_shadows();
    route_controller_helpers(
        &mut vm_ref,
        Rc::new(|_| Ok(Value::Object(None))),
        Rc::new(|_| Ok(Value::None)),
    )
    .unwrap();
    crate::hit::Pack.register(&mut vm_ref).unwrap();
    ow_inventory::attach_mesh::register(&mut vm_ref).unwrap();
    assert!(vm_ref.native_shadows().is_empty());
    let wpc_r = vm_ref.find_class("WillowGame.WillowPlayerController").unwrap();
    let hud_r = vm_ref.find_class("WillowGame.WillowHUD").unwrap();
    let mov_r = vm_ref.find_class("WillowGame.WillowHUDGFxMovie").unwrap();
    let c_r = vm_ref.instantiate(wpc_r, "PC").unwrap();
    let h_r = vm_ref.instantiate(hud_r, "WHUD").unwrap();
    let m_r = vm_ref.instantiate(mov_r, "Mov").unwrap();
    set_prop(&mut vm_ref, h_r, "HUDMovie", Value::Object(Some(m_r)));
    set_prop(&mut vm_ref, c_r, "myHUD", Value::Object(Some(h_r)));
    let f_hud_r = vm_ref.find_function(GET_HUD_MOVIE).unwrap();
    assert_eq!(
        vm_ref.call(f_hud_r, Some(c_r), vec![]).unwrap().ret,
        Value::Object(None),
        "Reference mode dispatches to mission's body unchanged"
    );
}

#[test]
fn reference_mode_binds_nothing_from_l13_injured_tail() {
    let (mut vm, _dir) = setup_vm("ref-noop", ParityMode::Reference);
    for path in [
        SETUP_POST_PROCESS_OVERLAY,
        UPDATE_PLAYER_POST_PROCESS_OVERLAY,
        TICK_POST_PROCESS_CHAIN_MODIFIERS,
        WEAPON_B_ZOOMED,
        SET_INSTANCE_DATA_OWNER_VISIBILITY,
        UPDATE_INJURED_OVERRIDE_ANIM_NODE,
        ON_PLAYER_EVENT,
        INCREMENT_INT_STAT,
        SET_TICK_GROUP,
        SET_ABSOLUTE,
        SET_ONLY_OWNER_SEE,
        SET_IGNORE_OWNER_HIDDEN,
        SET_DEPTH_PRIORITY_GROUP,
        SET_IN_WORLD_FOREGROUND,
        SET_MATERIAL_PARAMETER,
        SET_FLOAT_PARAMETER,
        SET_OWNER_NO_SEE_PATH,
        SET_TEMPLATE_PATH,
        ACTIVATE_SYSTEM_PATH,
        FORCE_REMOVE_TARGET,
        PLAY_UI_AK_EVENT,
        GET_HUD_MOVIE,
    ] {
        let id = vm.find_function(path).unwrap();
        assert!(!vm.is_bound(id), "{path} must stay unbound in ParityMode::Reference");
    }
}

/// Approved Hub Ruling L14-R4 (`ParityMode::Off` only):
/// - With `HeadlessPresentation` ON (independent of `ParticleEngineFlags`, matching `run_combat`):
///   - `SetTemplate` accepts an unloaded lazy `NewTemplate` (without loading) and `None`, rejects a resident
///     non-`ParticleSystem` write-free, commits `Template` and `bIsViewRelevanceDirty = true`, and logs
///     `SET_TEMPLATE_HEADLESS_LINE`.
///   - `ActivateSystem` commits `bIsActive = true`, `bSuppressSpawning = false`, `bWasDeactivated = false`,
///     `bWasCompleted = false` (and `bJustAttached = true` only when `bFlagAsJustAttached` is true), and logs
///     `ACTIVATE_SYSTEM_HEADLESS_LINE`.
/// - When `HeadlessPresentation` is OFF (with or without `ParticleEngineFlags`, matching `equip_run`), both natives
///   delegate unchanged to `run_set_template` / `run_activate_system`.
#[test]
fn hub_ruling_l14_r4_headless_particle_set_template_and_activate_system() {
    let (mut vm, _dir) = setup_vm("l14-r4-headless", ParityMode::Off);
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let psc_cls = vm.find_class("Engine.ParticleSystemComponent").unwrap();
    let psys_cls = vm.find_class("Engine.ParticleSystem").unwrap();
    let f_set_tpl = vm.find_function(SET_TEMPLATE_PATH).unwrap();
    let f_act = vm.find_function(ACTIVATE_SYSTEM_PATH).unwrap();

    let psc = vm.instantiate(psc_cls, "ScreenPsc").unwrap();
    let actor = vm.instantiate(actor_cls, "NotAParticleSystem").unwrap();
    let resident_tpl = vm.instantiate(psys_cls, "ResidentTpl").unwrap();
    let cold_tpl = lazy_ref(&mut vm, "Engine.HoldDownState");
    assert!(vm.defs.is_unloaded(&vm.space, cold_tpl));

    // 1. HeadlessPresentation OFF + no ParticleEngineFlags -> delegates to run_set_template / run_activate_system.
    expect_not_yet(
        vm.call(f_set_tpl, Some(psc), vec![Value::Object(Some(resident_tpl))]).unwrap_err(),
        Missing::LayerAbsent(ow_inventory::attach_mesh::particle_activation::HARNESS_LAYER),
    );
    expect_not_yet(
        vm.call(f_act, Some(psc), vec![Value::Bool(true)]).unwrap_err(),
        Missing::LayerAbsent(ow_inventory::attach_mesh::particle_activation::HARNESS_LAYER),
    );

    // 2. Enable HeadlessPresentation (still no ParticleEngineFlags) -> L14-R4 stand-in active!
    vm.add_service(HeadlessPresentation).unwrap();

    // 2a. SetTemplate with unloaded lazy ParticleSystem commits Template + bIsViewRelevanceDirty without loading!
    set_prop(&mut vm, psc, "bIsViewRelevanceDirty", Value::Bool(false));
    let loads_before = vm.defs.load_transitions();
    let logs_before = vm.log.len();
    assert_eq!(
        vm.call(f_set_tpl, Some(psc), vec![Value::Object(Some(cold_tpl))]).unwrap().ret,
        Value::None
    );
    assert_eq!(vm.defs.load_transitions(), loads_before, "L14-R4 SetTemplate must not load lazy NewTemplate");
    assert!(vm.defs.is_unloaded(&vm.space, cold_tpl));
    assert_eq!(get_prop(&vm, psc, "Template"), Value::Object(Some(cold_tpl)));
    assert_eq!(get_prop(&vm, psc, "bIsViewRelevanceDirty"), Value::Bool(true));
    assert_eq!(vm.log.len(), logs_before + 1);
    assert_eq!(vm.log.last().map(String::as_str), Some(SET_TEMPLATE_HEADLESS_LINE));

    // 2b. Resident non-ParticleSystem rejected write-free with VmError::Script.
    let writes_before = vm.space.heap.committed_writes();
    let err = vm
        .call(f_set_tpl, Some(psc), vec![Value::Object(Some(actor))])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(vm.space.heap.committed_writes(), writes_before, "write-free on bad NewTemplate");
    assert_eq!(get_prop(&vm, psc, "Template"), Value::Object(Some(cold_tpl)));

    // 2c. SetTemplate(None) clears Template and logs one harness input line.
    let logs_before = vm.log.len();
    vm.call(f_set_tpl, Some(psc), vec![Value::Object(None)]).unwrap();
    assert_eq!(get_prop(&vm, psc, "Template"), Value::Object(None));
    assert_eq!(vm.log.len(), logs_before + 1);
    assert_eq!(vm.log.last().map(String::as_str), Some(SET_TEMPLATE_HEADLESS_LINE));

    // 2d. ActivateSystem(false / omitted) commits the 4 flags and leaves bJustAttached untouched.
    set_prop(&mut vm, psc, "bIsActive", Value::Bool(false));
    set_prop(&mut vm, psc, "bSuppressSpawning", Value::Bool(true));
    set_prop(&mut vm, psc, "bWasDeactivated", Value::Bool(true));
    set_prop(&mut vm, psc, "bWasCompleted", Value::Bool(true));
    set_prop(&mut vm, psc, "bJustAttached", Value::Bool(false));
    let logs_before = vm.log.len();
    assert_eq!(vm.call(f_act, Some(psc), vec![]).unwrap().ret, Value::None);
    assert_eq!(get_prop(&vm, psc, "bIsActive"), Value::Bool(true));
    assert_eq!(get_prop(&vm, psc, "bSuppressSpawning"), Value::Bool(false));
    assert_eq!(get_prop(&vm, psc, "bWasDeactivated"), Value::Bool(false));
    assert_eq!(get_prop(&vm, psc, "bWasCompleted"), Value::Bool(false));
    assert_eq!(get_prop(&vm, psc, "bJustAttached"), Value::Bool(false));
    assert_eq!(vm.log.len(), logs_before + 1);
    assert_eq!(vm.log.last().map(String::as_str), Some(ACTIVATE_SYSTEM_HEADLESS_LINE));

    // 2e. ActivateSystem(true) also sets bJustAttached = true.
    set_prop(&mut vm, psc, "bIsActive", Value::Bool(false));
    set_prop(&mut vm, psc, "bJustAttached", Value::Bool(false));
    let logs_before = vm.log.len();
    assert_eq!(vm.call(f_act, Some(psc), vec![Value::Bool(true)]).unwrap().ret, Value::None);
    assert_eq!(get_prop(&vm, psc, "bIsActive"), Value::Bool(true));
    assert_eq!(get_prop(&vm, psc, "bJustAttached"), Value::Bool(true));
    assert_eq!(vm.log.len(), logs_before + 1);
    assert_eq!(vm.log.last().map(String::as_str), Some(ACTIVATE_SYSTEM_HEADLESS_LINE));

    // 3. Even when ParticleEngineFlags::SLICE is ALSO installed alongside HeadlessPresentation (matching run_combat),
    //    both SetTemplate and ActivateSystem STILL take the L14-R4 headless path and log their harness input lines!
    add_particle_engine_flags(&mut vm, ParticleEngineFlags::SLICE).unwrap();
    set_prop(&mut vm, psc, "bIsViewRelevanceDirty", Value::Bool(false));
    set_prop(&mut vm, psc, "bIsActive", Value::Bool(false));
    set_prop(&mut vm, psc, "bJustAttached", Value::Bool(false));
    let loads_before = vm.defs.load_transitions();
    let logs_before = vm.log.len();
    assert_eq!(
        vm.call(f_set_tpl, Some(psc), vec![Value::Object(Some(cold_tpl))]).unwrap().ret,
        Value::None
    );
    assert_eq!(vm.defs.load_transitions(), loads_before, "lazy NewTemplate still not loaded");
    assert_eq!(get_prop(&vm, psc, "Template"), Value::Object(Some(cold_tpl)));
    assert_eq!(get_prop(&vm, psc, "bIsViewRelevanceDirty"), Value::Bool(true));
    assert_eq!(vm.log.len(), logs_before + 1);
    assert_eq!(vm.log.last().map(String::as_str), Some(SET_TEMPLATE_HEADLESS_LINE));
    assert_eq!(vm.call(f_act, Some(psc), vec![Value::Bool(true)]).unwrap().ret, Value::None);
    assert_eq!(get_prop(&vm, psc, "bIsActive"), Value::Bool(true));
    assert_eq!(get_prop(&vm, psc, "bJustAttached"), Value::Bool(true));
    assert_eq!(vm.log.len(), logs_before + 2);
    assert_eq!(vm.log.last().map(String::as_str), Some(ACTIVATE_SYSTEM_HEADLESS_LINE));

    // 4. Sol r2 MED: switching VM parity from Off to Reference disables L14-R4 stand-in even while
    //    HeadlessPresentation remains registered (neither commits stand-in writes nor logs R4 lines).
    vm.parity = ParityMode::Reference;
    set_prop(&mut vm, psc, "bIsViewRelevanceDirty", Value::Bool(false));
    set_prop(&mut vm, psc, "bIsActive", Value::Bool(false));
    set_prop(&mut vm, psc, "bJustAttached", Value::Bool(false));
    let logs_ref = vm.log.len();
    let writes_ref = vm.space.heap.committed_writes();
    {
        let mut call = ow_vm::api::NativeCall::new(
            &mut vm,
            f_set_tpl,
            Some(psc),
            vec![ow_vm::api::Arg::new(Value::Object(Some(cold_tpl)), false, true)],
        );
        expect_not_yet(
            psc_set_template_native(&mut call).unwrap_err(),
            Missing::LayerAbsent(ow_world::world::component_setters::DEFS_LAYER),
        );
    }
    {
        let mut call = ow_vm::api::NativeCall::new(
            &mut vm,
            f_act,
            Some(psc),
            vec![ow_vm::api::Arg::new(Value::Bool(true), false, true)],
        );
        expect_not_yet(
            psc_activate_system_native(&mut call).unwrap_err(),
            Missing::LayerAbsent(ow_world::world::component_setters::DEFS_LAYER),
        );
    }
    assert_eq!(vm.log.len(), logs_ref, "Reference mode switch must not log R4 headless lines");
    assert_eq!(vm.space.heap.committed_writes(), writes_ref, "Reference mode switch must not commit R4 writes");
    assert_eq!(get_prop(&vm, psc, "bIsViewRelevanceDirty"), Value::Bool(false));
    assert_eq!(get_prop(&vm, psc, "bIsActive"), Value::Bool(false));
    assert_eq!(get_prop(&vm, psc, "bJustAttached"), Value::Bool(false));
}

/// Sol r2 MED: when `OnPlayerEvent` matches an open event and mutates `BehaviorProvider` state (event trigger count
/// and bound output variables) before a behavior returns `NotYet` with ZERO heap/RNG/load writes, the error is still
/// marked `after_partial_writes`; payload preflight refusals before event dispatch stay unmarked.
#[test]
fn on_player_event_marks_not_yet_after_provider_state_mutation() {
    let (mut vm, _dir) = setup_vm("player-event-partial", ParityMode::Off);
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let pepd_cls = vm.find_class("WillowGame.PlayerEventProviderDefinition").unwrap();
    let bk_cls = vm.find_class("GearboxFramework.BehaviorKernel").unwrap();
    let pepd = vm.instantiate(pepd_cls, "PlayerEvents").unwrap();
    let bk_obj = vm.instantiate(bk_cls, "Kernel").unwrap();
    let consumer = vm.instantiate(actor_cls, "Consumer").unwrap();
    let instigator = vm.instantiate(actor_cls, "Instigator").unwrap();
    let other = vm.instantiate(actor_cls, "Other").unwrap();
    let f_ev = vm.find_function(ON_PLAYER_EVENT).unwrap();

    kernel_natives::Pack.register(&mut vm).unwrap();
    let f_reg = vm.find_function("GearboxFramework.BehaviorKernel.RegisterBehaviorConsumer").unwrap();
    let f_init = vm.find_function("GearboxFramework.BehaviorKernel.IntializeBehaviorProviderForConsumer").unwrap();
    let handle_val = vm.call(f_reg, Some(bk_obj), vec![Value::Object(Some(consumer))]).unwrap().ret;
    let pid = kernel_natives::consumer_pid(&vm, &handle_val).unwrap();

    // 1. Payload preflight refusal (Kismet output var on LinkId 19): provider state untouched -> NOT marked partial.
    let bad_bpd = make_two_output_bpd(&mut vm, "GearboxFramework.GoodBpdDef", 6, 5); // var 0 = BVAR_Kismet (unsupported)
    vm.call(f_init, Some(bk_obj), vec![handle_val.clone(), Value::Object(Some(bad_bpd))]).unwrap();
    set_prop(&mut vm, pepd, "BehaviorProviderDefinition", Value::Object(Some(bad_bpd)));
    let err_preflight = vm
        .call(
            f_ev,
            Some(pepd),
            vec![handle_val.clone(), Value::Byte(19), Value::Object(Some(instigator)), Value::Object(Some(other))],
        )
        .unwrap_err();
    match err_preflight {
        VmError::NotYet(n) => {
            assert!(!n.to_string().contains("stopped after partial writes"), "preflight must stay unmarked: {n}");
        }
        other => panic!("expected unmarked NotYet on payload preflight, got {other:?}"),
    }

    // 2. Matched event mutates provider trigger_count & bound vars, then behavior returns NotYet with 0 heap/RNG/load
    //    writes -> MUST be marked "stopped after partial writes"!
    let ok_bpd = make_two_output_bpd(&mut vm, "GearboxFramework.SplitBpdDef", 5, 5);
    vm.call(f_init, Some(bk_obj), vec![handle_val.clone(), Value::Object(Some(ok_bpd))]).unwrap();
    let ok_path = stock_path(&vm, ok_bpd).unwrap();
    kernel_natives::with_provider(&mut vm, pid, &ok_path, |_vm, p| {
        p.handle(
            "GearboxFramework.Behavior_ToyOut19",
            Handler::Run(Rc::new(|_, _, _, _| {
                Err(VmError::NotYet(NotYet::not_read("toy zero-write behavior refusal", RECORD)).into())
            })),
        );
    })
    .unwrap()
    .unwrap();
    set_prop(&mut vm, pepd, "BehaviorProviderDefinition", Value::Object(Some(ok_bpd)));

    let w0 = vm.space.heap.committed_writes();
    let r0 = vm.rng.draws();
    let l0 = vm.defs.load_transitions();
    let err_dispatch = vm
        .call(
            f_ev,
            Some(pepd),
            vec![handle_val, Value::Byte(19), Value::Object(Some(instigator)), Value::Object(Some(other))],
        )
        .unwrap_err();
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions()), (w0, r0, l0));
    match err_dispatch {
        VmError::NotYet(n) => {
            assert!(
                n.to_string().contains("stopped after partial writes"),
                "NotYet after provider state mutation must be marked partial: {n}"
            );
        }
        other => panic!("expected partial-writes NotYet after provider mutation, got {other:?}"),
    }
    let count = kernel_natives::with_provider(&mut vm, pid, &ok_path, |_vm, p| {
        p.event_trigger_count("OnPlayerEvent")
    })
    .unwrap()
    .unwrap();
    assert_eq!(count, 1, "provider trigger count mutated before behavior returned NotYet");
}

/// `NATIVE_ADD_HIT_LOCATION.md` §3.2 & §4 item 4 (`IMPL-FORCE-REMOVE-TARGET-GAPS`, decision `2026-12-05-54`):
/// covers parent-delegation `NotRead` precedence over local no-match (`ParentDenAI`, `MyDen`, `PopulationMaster` via
/// `PopulationOpportunityIndex`, and `ParentEncounter`), active `CurrentTarget` `NotRead` (both with empty `Targets`
/// and with matching `Targets`), unmounted `WillowPlayerPawn` entry removal preserving neighbor order and avoiding
/// eager residency on trailing entries, vehicle/Targetable/`TheAIFactory`/non-player `NotRead` refusals with zero
/// writes, and residency-only-on-dereference on unloaded targets and globals.
#[test]
fn force_remove_target_reconciled_off_contract_and_parent_precedence() {
    use ow_world::query::WorldQuery;

    // Build minimal synthetic Engine / GearboxFramework / WillowGame packages carrying every cooked field used by §3.2.
    let engine_bytes = {
        let mut t = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Byte", "Name", "Struct", "Array", "Interface"]);
        let object = t.class("Object", 0);
        let actor = t.class("Actor", object);
        t.prop("Object", actor, "Base", 0, actor);
        t.prop("Object", actor, "Owner", 0, actor);
        let actor_comp = t.class("ActorComponent", object);
        t.prop("Object", actor_comp, "Owner", 0, object);
        let pawn = t.class("Pawn", actor);
        let vehicle = t.class("Vehicle", pawn);
        t.prop("Object", pawn, "DrivenVehicle", 0, vehicle);
        t.build()
    };
    let gearbox_bytes = {
        let mut t = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Byte", "Name", "Struct", "Array", "Interface"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let actor_comp = t.p.add_import("Core", "Class", eng_pkg, "ActorComponent");

        let ai_factory_cls = t.class("GearboxAIFactory", object);
        let globals_cls = t.class("GearboxGlobals", object);
        t.prop("Object", globals_cls, "TheAIFactory", 0, ai_factory_cls);

        let gbx_mind = t.class("GearboxMind", actor);
        t.prop("Int", gbx_mind, "PopulationOpportunityIndex", 0, 0);

        let mti = t.class("MindTargetInfo", object);
        t.prop("Object", mti, "Target", 0, actor);

        let ai_comp = t.class("AIComponent", actor_comp);
        t.prop("Object", ai_comp, "AI", 0, object);
        t.prop("Object", ai_comp, "CurrentTarget", 0, actor);
        toy_array_of(&mut t, ai_comp, "Targets", "Object", mti);
        native_fn(&mut t, ai_comp, "ForceRemoveTarget", &[("Object", "Target", 0, actor)], None);

        // Cold unloaded GearboxGlobals and MindTargetInfo exports reachable lazily via ColdHolder.
        let holder = t.class("GbxColdHolder", object);
        t.prop("Object", holder, "Target", 0, object);
        let cold_globals = cold_export(&mut t, globals_cls, "ColdGlobals");
        let cold_mti = cold_export(&mut t, mti, "ColdMti");
        let p_g = obj_prop_payload(&mut t, "Target", cold_globals);
        t.p.add_export_with(Export::new(holder, "HoldColdGlobals", p_g));
        let p_m = obj_prop_payload(&mut t, "Target", cold_mti);
        t.p.add_export_with(Export::new(holder, "HoldColdMti", p_m));
        t.build()
    };
    let willow_bytes = {
        let mut t = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Byte", "Name", "Struct", "Array", "Interface"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let pawn = t.p.add_import("Core", "Class", eng_pkg, "Pawn");
        let vehicle = t.p.add_import("Core", "Class", eng_pkg, "Vehicle");

        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let gbx_mind = t.p.add_import("Core", "Class", gbx_pkg, "GearboxMind");
        let mti = t.p.add_import("Core", "Class", gbx_pkg, "MindTargetInfo");
        let ai_comp = t.p.add_import("Core", "Class", gbx_pkg, "AIComponent");

        let wpawn = t.class("WillowPawn", pawn);
        let wppawn = t.class("WillowPlayerPawn", wpawn);
        let waipawn = t.class("WillowAIPawn", wpawn);
        let _wveh_base = t.class("WillowVehicleBase", vehicle);

        let wmind = t.class("WillowMind", gbx_mind);
        let wmti = t.class("WillowMindTargetInfo", mti);
        t.prop("Object", wmti, "Targetable", 0, object);

        let enc = t.class("PopulationEncounter", actor);
        let den = t.class("PopulationOpportunityDen", actor);
        let wai_comp = t.class("WillowAIComponent", ai_comp);
        t.prop("Object", wai_comp, "MyWillowMind", 0, wmind);
        t.prop("Object", wai_comp, "MyDen", 0, den);
        let den_ai_comp = t.class("WillowAIDenComponent", wai_comp);
        t.prop("Object", den_ai_comp, "ParentDenAI", 0, den_ai_comp);
        t.prop("Object", den, "AIComponent", 0, den_ai_comp);
        t.prop("Object", den, "ParentEncounter", 0, enc);
        t.prop("Object", enc, "AIComponent", 0, den_ai_comp);

        let holder = t.class("WillowColdHolder", object);
        t.prop("Object", holder, "Target", 0, object);
        let cold_player = cold_export(&mut t, wppawn, "ColdMaya");
        let p_p = obj_prop_payload(&mut t, "Target", cold_player);
        t.p.add_export_with(Export::new(holder, "HoldColdMaya", p_p));
        let _ = waipawn;
        t.build()
    };

    let dir = temp_dir("force-remove-target-gaps");
    std::fs::write(dir.join("Engine.upk"), engine_bytes).unwrap();
    std::fs::write(dir.join("GearboxFramework.upk"), gearbox_bytes).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), willow_bytes).unwrap();
    let defs = DefStore::open(dir, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).unwrap();
    vm.audit_native_shadows();
    crate::hit::Pack.register(&mut vm).unwrap();
    assert!(vm.native_shadows().is_empty(), "zero native shadows: {:?}", vm.native_shadows());

    let f_rm = vm.find_function(FORCE_REMOVE_TARGET).unwrap();
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let wppawn_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let waipawn_cls = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let veh_cls = vm.find_class("WillowGame.WillowVehicleBase").unwrap();
    let wmind_cls = vm.find_class("WillowGame.WillowMind").unwrap();
    let wai_cls = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let den_ai_cls = vm.find_class("WillowGame.WillowAIDenComponent").unwrap();
    let den_cls = vm.find_class("WillowGame.PopulationOpportunityDen").unwrap();
    let enc_cls = vm.find_class("WillowGame.PopulationEncounter").unwrap();
    let wmti_cls = vm.find_class("WillowGame.WillowMindTargetInfo").unwrap();
    let globals_cls = vm.find_class("GearboxFramework.GearboxGlobals").unwrap();
    let factory_cls = vm.find_class("GearboxFramework.GearboxAIFactory").unwrap();

    let maya = vm.instantiate(wppawn_cls, "Maya").unwrap();
    let other_actor = vm.instantiate(actor_cls, "OtherActor").unwrap();
    let floor_actor = vm.instantiate(actor_cls, "FloorActor").unwrap();
    let ai_minion = vm.instantiate(waipawn_cls, "Minion").unwrap();
    let runner = vm.instantiate(veh_cls, "Runner").unwrap();
    let cold_maya = lazy_ref(&mut vm, "WillowGame.HoldColdMaya");
    let cold_globals = lazy_ref(&mut vm, "GearboxFramework.HoldColdGlobals");
    let cold_mti = lazy_ref(&mut vm, "GearboxFramework.HoldColdMti");

    let rec_other = vm.instantiate(wmti_cls, "RecOther").unwrap();
    set_prop(&mut vm, rec_other, "Target", Value::Object(Some(other_actor)));
    let rec_maya = vm.instantiate(wmti_cls, "RecMaya").unwrap();
    set_prop(&mut vm, rec_maya, "Target", Value::Object(Some(maya)));
    set_prop(&mut vm, rec_maya, "Targetable", Value::Object(None));
    let rec_minion = vm.instantiate(wmti_cls, "RecMinion").unwrap();
    set_prop(&mut vm, rec_minion, "Target", Value::Object(Some(ai_minion)));

    // Install WorldQuery with cold globals initially to prove no-op paths never dereference GearboxGlobals.
    let wq = vm.add_service(WorldQuery::new()).unwrap();
    wq.borrow_mut().set_globals(cold_globals);

    // 1. Standalone no-op cases (Target == None, empty Targets, non-matching Targets, unloaded non-matching Target):
    //    zero writes and zero loads.
    let comp = vm.instantiate(wai_cls, "StandaloneAI").unwrap();
    set_prop(&mut vm, comp, "CurrentTarget", Value::Object(Some(other_actor)));
    let (w0, l0) = (vm.space.heap.committed_writes(), vm.defs.load_transitions());
    vm.call(f_rm, Some(comp), vec![Value::Object(None)]).unwrap();
    vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap();
    vm.call(f_rm, Some(comp), vec![Value::Object(Some(cold_maya))]).unwrap();
    assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), (w0, l0));

    set_prop(&mut vm, comp, "Targets", Value::array(vec![Value::Object(None), Value::Object(Some(rec_other))]));
    let (w0, l0) = (vm.space.heap.committed_writes(), vm.defs.load_transitions());
    vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap();
    vm.call(f_rm, Some(comp), vec![Value::Object(Some(cold_maya))]).unwrap();
    assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), (w0, l0));

    // 2. Parent delegation takes precedence over local no-match (and Target == None) with ZERO writes:
    // 2a. WillowAIDenComponent.ParentDenAI != None.
    let parent_den_comp = vm.instantiate(den_ai_cls, "ParentDenComp").unwrap();
    let child_den_comp = vm.instantiate(den_ai_cls, "ChildDenComp").unwrap();
    set_prop(&mut vm, child_den_comp, "ParentDenAI", Value::Object(Some(parent_den_comp)));
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(vm.call(f_rm, Some(child_den_comp), vec![Value::Object(None)]).unwrap_err(), Missing::NotRead);
    assert!(n.what.contains("parent AI component delegation"), "{}", n.what);
    expect_not_yet(vm.call(f_rm, Some(child_den_comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Self-cycle in ParentDenAI -> VmError::Script.
    set_prop(&mut vm, child_den_comp, "ParentDenAI", Value::Object(Some(child_den_comp)));
    assert!(matches!(
        vm.call(f_rm, Some(child_den_comp), vec![Value::Object(Some(maya))]).unwrap_err(),
        VmError::Script { .. }
    ));

    // 2b. WillowAIComponent.MyDen -> Den.AIComponent != me refuses even on empty local Targets;
    //     on the den's OWN component (`den.AIComponent == me`), MyDen is self (not a parent) -> no-op.
    let den = vm.instantiate(den_cls, "Den0").unwrap();
    set_prop(&mut vm, den, "AIComponent", Value::Object(Some(parent_den_comp)));
    let child_by_den = vm.instantiate(wai_cls, "ChildByDen").unwrap();
    set_prop(&mut vm, child_by_den, "MyDen", Value::Object(Some(den)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(child_by_den), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);
    set_prop(&mut vm, parent_den_comp, "MyDen", Value::Object(Some(den)));
    vm.call(f_rm, Some(parent_den_comp), vec![Value::Object(Some(maya))]).unwrap();

    // 2c. WillowMind.PopulationOpportunityIndex -> PopulationMaster -> Den.AIComponent != me.
    let pop_master = vm.add_service(PopulationMaster::default()).unwrap();
    pop_master.borrow_mut().set_opportunity(0, den);
    let mind_in_den = vm.instantiate(wmind_cls, "MindInDen").unwrap();
    set_prop(&mut vm, mind_in_den, "PopulationOpportunityIndex", Value::Int(0));
    let child_by_mind = vm.instantiate(wai_cls, "ChildByMind").unwrap();
    set_prop(&mut vm, child_by_mind, "MyWillowMind", Value::Object(Some(mind_in_den)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(child_by_mind), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 2d. Den.ParentEncounter -> Encounter.AIComponent != me (both via MyDen alone AND via AI = den).
    let enc = vm.instantiate(enc_cls, "Enc0").unwrap();
    let enc_comp = vm.instantiate(den_ai_cls, "EncComp").unwrap();
    set_prop(&mut vm, enc, "AIComponent", Value::Object(Some(enc_comp)));
    set_prop(&mut vm, den, "ParentEncounter", Value::Object(Some(enc)));
    // parent_den_comp currently only has MyDen = den (AI = None, Owner = None): must still refuse via Den.ParentEncounter.
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(parent_den_comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);
    set_prop(&mut vm, parent_den_comp, "AI", Value::Object(Some(den)));
    expect_not_yet(vm.call(f_rm, Some(parent_den_comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);

    // 2e. Child with MyDen == None whose Owner is Den (Den.AIComponent != me), or whose Mind.Owner is Den (with no
    //     PopulationMaster entry for that mind), or whose Owner/Outer is a distinct AIComponent -> NotRead, zero writes.
    let child_by_owner_den = vm.instantiate(wai_cls, "ChildByOwnerDen").unwrap();
    set_prop(&mut vm, child_by_owner_den, "Owner", Value::Object(Some(den)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_rm, Some(child_by_owner_den), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);

    let mind_owner_den = vm.instantiate(wmind_cls, "MindOwnerDen").unwrap();
    set_prop(&mut vm, mind_owner_den, "PopulationOpportunityIndex", Value::Int(99));
    set_prop(&mut vm, mind_owner_den, "Owner", Value::Object(Some(den)));
    let child_by_mind_owner = vm.instantiate(wai_cls, "ChildByMindOwner").unwrap();
    set_prop(&mut vm, child_by_mind_owner, "MyWillowMind", Value::Object(Some(mind_owner_den)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_rm, Some(child_by_mind_owner), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);

    let child_by_owner_ai = vm.instantiate(wai_cls, "ChildByOwnerAI").unwrap();
    set_prop(&mut vm, child_by_owner_ai, "Owner", Value::Object(Some(parent_den_comp)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_rm, Some(child_by_owner_ai), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);

    let child_by_outer_ai = vm.instantiate(wai_cls, "ChildByOuterAI").unwrap();
    vm.space.heap.get_mut(child_by_outer_ai).unwrap().outer = Some(parent_den_comp);
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_rm, Some(child_by_outer_ai), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 3. Active CurrentTarget teardown -> NotRead with zero writes (both empty Targets and matching Targets).
    set_prop(&mut vm, comp, "CurrentTarget", Value::Object(Some(maya)));
    set_prop(&mut vm, comp, "Targets", Value::array(vec![]));
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert!(n.what.contains("active CurrentTarget"), "{}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    set_prop(&mut vm, comp, "Targets", Value::array(vec![Value::Object(Some(rec_maya))]));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);
    assert_eq!(get_prop(&vm, comp, "Targets").elements().unwrap().len(), 1);

    // Clear CurrentTarget to non-matching actor for matched-Targets tests below.
    set_prop(&mut vm, comp, "CurrentTarget", Value::Object(Some(other_actor)));

    // 4. Matched entry with cold GearboxGlobals refuses with NotRead and zero writes / zero loads.
    let (w0, l0) = (vm.space.heap.committed_writes(), vm.defs.load_transitions());
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), (w0, l0));

    // Resident GearboxGlobals with TheAIFactory != None -> NotRead with zero writes.
    let globals = vm.instantiate(globals_cls, "GbxGlobals").unwrap();
    let factory = vm.instantiate(factory_cls, "AIFactory").unwrap();
    set_prop(&mut vm, globals, "TheAIFactory", Value::Object(Some(factory)));
    wq.borrow_mut().set_globals(globals);
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert!(n.what.contains("TheAIFactory"), "{}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Clear TheAIFactory = None (absent) for transfer-gate & clean removal tests.
    set_prop(&mut vm, globals, "TheAIFactory", Value::Object(None));

    // 5. Matched-entry transfer gates -> NotRead with zero writes:
    // 5a. Non-WillowPlayerPawn target (WillowAIPawn minion).
    set_prop(&mut vm, comp, "Targets", Value::array(vec![Value::Object(Some(rec_minion))]));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(ai_minion))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 5b. Unloaded WillowPlayerPawn target in Targets -> NotRead, zero loads.
    let rec_cold_maya = vm.instantiate(wmti_cls, "RecColdMaya").unwrap();
    set_prop(&mut vm, rec_cold_maya, "Target", Value::Object(Some(cold_maya)));
    set_prop(&mut vm, comp, "Targets", Value::array(vec![Value::Object(Some(rec_cold_maya))]));
    let (w0, l0) = (vm.space.heap.committed_writes(), vm.defs.load_transitions());
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(cold_maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), (w0, l0));

    // 5c. Mounted WillowPlayerPawn via DrivenVehicle != None, then via Base == Vehicle.
    set_prop(&mut vm, comp, "Targets", Value::array(vec![Value::Object(Some(rec_maya))]));
    set_prop(&mut vm, maya, "DrivenVehicle", Value::Object(Some(runner)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);
    set_prop(&mut vm, maya, "DrivenVehicle", Value::Object(None));
    set_prop(&mut vm, maya, "Base", Value::Object(Some(runner)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 5d. Any non-None Targetable interface on WillowMindTargetInfo (both distinct AND handle-equal to maya,
    //     because ITargetable's replacement-actor virtual is unread) -> NotRead, zero writes.
    set_prop(&mut vm, maya, "Base", Value::Object(Some(floor_actor)));
    set_prop(&mut vm, rec_maya, "Targetable", Value::Object(Some(other_actor)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    set_prop(&mut vm, rec_maya, "Targetable", Value::Object(Some(maya)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(), Missing::NotRead);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 6. Clean removal: unmounted WillowPlayerPawn (non-vehicle Base, Targetable == None, TheAIFactory == None,
    //    CurrentTarget != maya) removes ONLY the matching entry, preserves neighbors, and does NOT load a trailing
    //    unloaded MindTargetInfo entry after the first match!
    set_prop(&mut vm, rec_maya, "Targetable", Value::Object(None));
    set_prop(
        &mut vm,
        comp,
        "Targets",
        Value::array(vec![
            Value::Object(Some(rec_other)),
            Value::Object(Some(rec_maya)),
            Value::Object(Some(cold_mti)),
        ]),
    );
    let l0 = vm.defs.load_transitions();
    assert_eq!(vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap().ret, Value::None);
    assert_eq!(vm.defs.load_transitions(), l0, "trailing unloaded MindTargetInfo must not be loaded");
    assert_eq!(
        get_prop(&vm, comp, "Targets"),
        Value::array(vec![Value::Object(Some(rec_other)), Value::Object(Some(cold_mti))])
    );
    assert_eq!(get_prop(&vm, comp, "CurrentTarget"), Value::Object(Some(other_actor)));
}

/// Sol r1 regression suite for `AIComponent.ForceRemoveTarget` (`PR #927`):
/// 1. Reflected `GearboxGlobals.ThePopulationMaster.OpportunityList` (struct `LoadedOpportunity`) resolves a parent
///    den component WITHOUT the Rust `PopulationMaster` test service.
/// 2. Skipped `Owner` tag on an owning mind AND skipped `TheAIFactory` tag on `GearboxGlobals` refuse write-free with
///    typed `NotRead` instead of falling back to `None`.
/// 3. Non-den ancestor `GearboxMind` holding a distinct `AIComponent` (when the first mind's `AIComponent` points back
///    to `me` and its `Owner` points to a parent mind with a distinct `AIComponent`) refuses write-free with `NotRead`.
/// 4. A two-node `Owner` cycle (`mind_a <-> mind_b`) refuses write-free with `NotRead` instead of falling through to
///    local removal.
#[test]
fn force_remove_target_sol_r1_reflected_pop_skipped_tags_non_den_ancestor_and_cycle() {
    use ow_package::testkit::ints;

    let dir = temp_dir("force-remove-target-sol-r1");

    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "Base", 0, actor);
        let comp = t.class("ActorComponent", obj);
        t.prop("Object", comp, "Owner", 0, actor);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "DrivenVehicle", 0, actor);
        t.build()
    };
    let gbx = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "ObjectProperty",
            "ArrayProperty",
            "StructProperty",
            "IntProperty",
        ]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let actor_comp = t.p.add_import("Core", "Class", eng_pkg, "ActorComponent");

        let mti = t.class("MindTargetInfo", obj);
        t.prop("Object", mti, "Target", 0, actor);

        let ai_comp = t.class("AIComponent", actor_comp);
        t.prop("Object", ai_comp, "AI", 0, obj);
        t.prop("Object", ai_comp, "CurrentTarget", 0, actor);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_comp, "Targets", "Object", mti);
        native_fn(&mut t, ai_comp, "ForceRemoveTarget", &[("Object", "Target", 0, actor)], None);

        let mind = t.class("GearboxMind", actor);
        t.prop("Object", mind, "AIComponent", 0, ai_comp);
        t.prop("Int", mind, "PopulationOpportunityIndex", 0, 0);

        let tracker_st = {
            let mut e = Export::new(t.import("ScriptStruct"), "PopulationOpportunityTracker", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", tracker_st, "LoadedOpportunity", 0, actor);

        let pop_master = t.class("PopulationMaster", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, pop_master, "OpportunityList", "Struct", tracker_st);

        let ai_factory = t.class("AIFactoryBase", obj);
        let globals = t.class("GearboxGlobals", obj);
        t.prop("Object", globals, "TheAIFactory", 0, ai_factory);
        t.prop("Object", globals, "ThePopulationMaster", 0, pop_master);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let pawn = t.p.add_import("Core", "Class", eng_pkg, "Pawn");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let ai_comp = t.p.add_import("Core", "Class", gbx_pkg, "AIComponent");
        let wpp = t.class("WillowPlayerPawn", pawn);
        let _ = wpp;
        let den = t.class("PopulationOpportunityDen", actor);
        t.prop("Object", den, "AIComponent", 0, ai_comp);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let mind_imp = t.p.add_import("Core", "Class", gbx_pkg, "GearboxMind");
        let globals_imp = t.p.add_import("Core", "Class", gbx_pkg, "GearboxGlobals");

        // Malformed 1-byte ObjectProperty tags so DefStore records them as skipped and leaves None in the slot.
        let mut mind_body = ints(&[0]);
        mind_body.extend(t.p.tag("Owner", "ObjectProperty", &[0x01]));
        mind_body.extend_from_slice(&t.none);
        t.p.add_export(mind_imp, "Mind_SkippedOwner", mind_body);

        let mut globals_body = ints(&[0]);
        globals_body.extend(t.p.tag("TheAIFactory", "ObjectProperty", &[0x01]));
        globals_body.extend_from_slice(&t.none);
        t.p.add_export(globals_imp, "Globals_SkippedFactory", globals_body);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
            ("GD_FrtSolR1.upk", data.as_slice()),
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
    // Intentionally do NOT register the Rust `PopulationMaster` service!
    let wq = vm.add_service(WorldQuery::default()).unwrap();
    register(&mut vm).unwrap();

    let ai_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let mind_cls = vm.find_class("GearboxFramework.GearboxMind").unwrap();
    let mti_cls = vm.find_class("GearboxFramework.MindTargetInfo").unwrap();
    let pop_cls = vm.find_class("GearboxFramework.PopulationMaster").unwrap();
    let globals_cls = vm.find_class("GearboxFramework.GearboxGlobals").unwrap();
    let wpp_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let den_cls = vm.find_class("WillowGame.PopulationOpportunityDen").unwrap();
    let f_rm = vm.find_method(ai_cls, "ForceRemoveTarget", None).unwrap().unwrap();

    let maya = vm.instantiate(wpp_cls, "Maya").unwrap();
    let make_comp_with_maya = |vm: &mut Vm, name: &str| {
        let c = vm.instantiate(ai_cls, name).unwrap();
        let rec = vm.instantiate(mti_cls, &format!("{name}_Rec")).unwrap();
        set_prop(vm, rec, "Target", Value::Object(Some(maya)));
        set_prop(vm, c, "Targets", Value::array(vec![Value::Object(Some(rec))]));
        c
    };

    // 1. Reflected GearboxGlobals.ThePopulationMaster.OpportunityList (without Rust PopulationMaster service).
    let globals = vm.instantiate(globals_cls, "GbxGlobals").unwrap();
    let pm = vm.instantiate(pop_cls, "PopMaster").unwrap();
    let den = vm.instantiate(den_cls, "Den0").unwrap();
    let den_comp = vm.instantiate(ai_cls, "DenComp").unwrap();
    set_prop(&mut vm, den, "AIComponent", Value::Object(Some(den_comp)));
    let p_opps = vm.space.prop(pop_cls, "OpportunityList").unwrap();
    let PropKind::Array(inner) = &vm.space.classes.decl(p_opps).unwrap().kind else {
        panic!("OpportunityList must be an array");
    };
    let PropKind::Struct(tracker_sid) = **inner else {
        panic!("OpportunityList inner must be a struct");
    };
    let mut tracker_val = vm.space.classes.struct_layout(tracker_sid).unwrap().zero().clone();
    if let Some(sv) = tracker_val.struct_mut() {
        sv.fields[0] = Value::Object(Some(den));
    }
    set_prop(&mut vm, pm, "OpportunityList", Value::array(vec![tracker_val]));
    set_prop(&mut vm, globals, "ThePopulationMaster", Value::Object(Some(pm)));
    wq.borrow_mut().set_globals(globals);

    let child_reflected_pop = make_comp_with_maya(&mut vm, "ChildReflectedPop");
    let mind_reflected_pop = vm.instantiate(mind_cls, "MindReflectedPop").unwrap();
    set_prop(&mut vm, mind_reflected_pop, "AIComponent", Value::Object(Some(child_reflected_pop)));
    set_prop(&mut vm, mind_reflected_pop, "PopulationOpportunityIndex", Value::Int(0));
    set_prop(&mut vm, child_reflected_pop, "AI", Value::Object(Some(mind_reflected_pop)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_rm, Some(child_reflected_pop), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Clear ThePopulationMaster for remaining subcases.
    set_prop(&mut vm, globals, "ThePopulationMaster", Value::Object(None));

    // 2a. Skipped `Owner` tag on owning mind -> NotRead, zero writes.
    let mind_skipped_owner = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("GD_FrtSolR1.Mind_SkippedOwner").unwrap())
        .unwrap()
        .unwrap();
    let child_skipped_owner = make_comp_with_maya(&mut vm, "ChildSkippedOwner");
    set_prop(&mut vm, child_skipped_owner, "AI", Value::Object(Some(mind_skipped_owner)));
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(
        vm.call(f_rm, Some(child_skipped_owner), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("skipped"), "expected skipped-property refusal, got {}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 2b. Skipped `TheAIFactory` tag on GearboxGlobals -> NotRead, zero writes.
    let globals_skipped_factory = vm
        .defs
        .find(
            &mut vm.space,
            &ow_core::ObjectPath::parse("GD_FrtSolR1.Globals_SkippedFactory").unwrap(),
        )
        .unwrap()
        .unwrap();
    wq.borrow_mut().set_globals(globals_skipped_factory);
    let comp_skipped_factory = make_comp_with_maya(&mut vm, "CompSkippedFactory");
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(
        vm.call(f_rm, Some(comp_skipped_factory), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("skipped"), "expected skipped TheAIFactory refusal, got {}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Restore clean globals (TheAIFactory == None).
    wq.borrow_mut().set_globals(globals);

    // 3. Non-den ancestor GearboxMind holding a distinct AIComponent (child mind.AIComponent == me,
    //    child mind.Owner == parent_mind, parent_mind.AIComponent == parent_comp != me) -> NotRead, zero writes.
    let child_non_den = make_comp_with_maya(&mut vm, "ChildNonDen");
    let parent_comp = vm.instantiate(ai_cls, "ParentMindComp").unwrap();
    let parent_mind = vm.instantiate(mind_cls, "ParentMind").unwrap();
    let child_mind = vm.instantiate(mind_cls, "ChildMind").unwrap();
    set_prop(&mut vm, parent_mind, "AIComponent", Value::Object(Some(parent_comp)));
    set_prop(&mut vm, parent_mind, "PopulationOpportunityIndex", Value::Int(-1));
    set_prop(&mut vm, child_mind, "AIComponent", Value::Object(Some(child_non_den)));
    set_prop(&mut vm, child_mind, "PopulationOpportunityIndex", Value::Int(-1));
    set_prop(&mut vm, child_mind, "Owner", Value::Object(Some(parent_mind)));
    set_prop(&mut vm, child_non_den, "AI", Value::Object(Some(child_mind)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_rm, Some(child_non_den), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 4. Two-node Owner cycle (mind_a <-> mind_b) -> NotRead, zero writes (never falls through to local removal).
    let child_cycle = make_comp_with_maya(&mut vm, "ChildCycle");
    let mind_a = vm.instantiate(mind_cls, "MindCycleA").unwrap();
    let mind_b = vm.instantiate(mind_cls, "MindCycleB").unwrap();
    set_prop(&mut vm, mind_a, "AIComponent", Value::Object(Some(child_cycle)));
    set_prop(&mut vm, mind_a, "PopulationOpportunityIndex", Value::Int(-1));
    set_prop(&mut vm, mind_b, "PopulationOpportunityIndex", Value::Int(-1));
    set_prop(&mut vm, mind_a, "Owner", Value::Object(Some(mind_b)));
    set_prop(&mut vm, mind_b, "Owner", Value::Object(Some(mind_a)));
    set_prop(&mut vm, child_cycle, "AI", Value::Object(Some(mind_a)));
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(
        vm.call(f_rm, Some(child_cycle), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("cyclic Owner chain"), "expected cyclic Owner chain refusal, got {}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);
    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 regression suite for `AIComponent.ForceRemoveTarget` (`PR #927`):
/// 1. Cooked export inheriting a skipped `Owner` tag from its cooked archetype (whose temporary archetype is freed
///    during load, so `is_skipped` is false while `is_skipped_or_inherited` is true) -> refuses write-free `NotRead`.
/// 2. Cooked `PopulationMaster` export whose `OpportunityList` struct element has a skipped nested `LoadedOpportunity`
///    tag -> `is_skipped_or_inherited` on `OpportunityList` refuses write-free `NotRead`.
/// 3. `PopulationOpportunityTracker` with a preceding multi-slot static array (`Pad[3]`) before `LoadedOpportunity`
///    -> `StructLayout::field` resolves slot `3` (not field ordinal `1`) and detects the den parent.
/// 4. Standalone initialized `AIComponent` with a bound `MyBlackboard` -> NOT treated as parent delegation; succeeds
///    on both `Target = None` and clean removal.
/// 5. `Target = None` on a standalone component with skipped `CurrentTarget` and `Targets` tags -> succeeds cleanly as
///    a write-free no-op (while non-null `Target` still refuses write-free `NotRead`).
#[test]
fn force_remove_target_sol_r2_cooked_arch_nested_skip_static_array_blackboard_and_null_target() {
    use ow_package::testkit::ints;

    let dir = temp_dir("force-remove-target-sol-r2");

    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "Base", 0, actor);
        let comp = t.class("ActorComponent", obj);
        t.prop("Object", comp, "Owner", 0, actor);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "DrivenVehicle", 0, actor);
        t.build()
    };
    let gbx = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "ObjectProperty",
            "ArrayProperty",
            "StructProperty",
            "IntProperty",
        ]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let actor_comp = t.p.add_import("Core", "Class", eng_pkg, "ActorComponent");

        let mti = t.class("MindTargetInfo", obj);
        t.prop("Object", mti, "Target", 0, actor);

        let bb = t.class("Blackboard", obj);
        let ai_comp = t.class("AIComponent", actor_comp);
        t.prop("Object", ai_comp, "AI", 0, obj);
        t.prop("Object", ai_comp, "MyBlackboard", 0, bb);
        t.prop("Object", ai_comp, "CurrentTarget", 0, actor);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_comp, "Targets", "Object", mti);
        native_fn(&mut t, ai_comp, "ForceRemoveTarget", &[("Object", "Target", 0, actor)], None);

        let mind = t.class("GearboxMind", actor);
        t.prop("Object", mind, "AIComponent", 0, ai_comp);
        t.prop("Int", mind, "PopulationOpportunityIndex", 0, 0);

        let tracker_st = {
            let mut e = Export::new(t.import("ScriptStruct"), "PopulationOpportunityTracker", vec![0u8; 16]);
            e.outer = obj;
            t.p.add_export_with(e)
        };
        t.prop("Object", tracker_st, "LoadedOpportunity", 0, actor);

        let pop_master = t.class("PopulationMaster", obj);
        ow_package::testkit::reflect::toy_array_of(&mut t, pop_master, "OpportunityList", "Struct", tracker_st);

        let ai_factory = t.class("AIFactoryBase", obj);
        let globals = t.class("GearboxGlobals", obj);
        t.prop("Object", globals, "TheAIFactory", 0, ai_factory);
        t.prop("Object", globals, "ThePopulationMaster", 0, pop_master);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let pawn = t.p.add_import("Core", "Class", eng_pkg, "Pawn");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let ai_comp = t.p.add_import("Core", "Class", gbx_pkg, "AIComponent");
        let _wpp = t.class("WillowPlayerPawn", pawn);
        let den = t.class("PopulationOpportunityDen", actor);
        t.prop("Object", den, "AIComponent", 0, ai_comp);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let mind_imp = t.p.add_import("Core", "Class", gbx_pkg, "GearboxMind");
        let pop_imp = t.p.add_import("Core", "Class", gbx_pkg, "PopulationMaster");
        let ai_imp = t.p.add_import("Core", "Class", gbx_pkg, "AIComponent");

        // 1. Cooked archetype with skipped Owner + child export inheriting it without re-tagging Owner.
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("Owner", "ObjectProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch_idx = t.p.add_export(mind_imp, "Mind_ArchSkippedOwner", arch_body);

        let mut child_body = ints(&[0]);
        child_body.extend_from_slice(&t.none);
        let mut child_exp = Export::new(mind_imp, "Mind_InheritsSkippedOwner", child_body);
        child_exp.archetype = arch_idx;
        t.p.add_export_with(child_exp);

        // 2. Cooked PopulationMaster with OpportunityList[0] having a skipped nested LoadedOpportunity tag.
        let mut elem_stream = Vec::new();
        elem_stream.extend(t.p.tag("LoadedOpportunity", "ObjectProperty", &[0x01]));
        elem_stream.extend_from_slice(&t.none);
        let mut arr_payload = ints(&[1]);
        arr_payload.extend_from_slice(&elem_stream);
        let mut pm_body = ints(&[0]);
        pm_body.extend(t.p.tag("OpportunityList", "ArrayProperty", &arr_payload));
        pm_body.extend_from_slice(&t.none);
        t.p.add_export(pop_imp, "PopMaster_NestedSkipped", pm_body);

        // 5. Cooked AIComponent (`Engine.ActorComponent` prefix = 8 bytes) with skipped CurrentTarget and Targets tags.
        let mut ai_body = ints(&[0, 0]);
        ai_body.extend(t.p.tag("CurrentTarget", "ObjectProperty", &[0x01]));
        ai_body.extend(t.p.tag("Targets", "ArrayProperty", &[0x01]));
        ai_body.extend_from_slice(&t.none);
        t.p.add_export(ai_imp, "Comp_SkippedLocal", ai_body);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
            ("GD_FrtSolR2.upk", data.as_slice()),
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
    let wq = vm.add_service(WorldQuery::default()).unwrap();
    register(&mut vm).unwrap();

    let ai_cls = vm.find_class("GearboxFramework.AIComponent").unwrap();
    let bb_cls = vm.find_class("GearboxFramework.Blackboard").unwrap();
    let mind_cls = vm.find_class("GearboxFramework.GearboxMind").unwrap();
    let mti_cls = vm.find_class("GearboxFramework.MindTargetInfo").unwrap();
    let pop_cls = vm.find_class("GearboxFramework.PopulationMaster").unwrap();
    let globals_cls = vm.find_class("GearboxFramework.GearboxGlobals").unwrap();
    let wpp_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let den_cls = vm.find_class("WillowGame.PopulationOpportunityDen").unwrap();
    let f_rm = vm.find_method(ai_cls, "ForceRemoveTarget", None).unwrap().unwrap();

    let maya = vm.instantiate(wpp_cls, "Maya").unwrap();
    let globals = vm.instantiate(globals_cls, "GbxGlobals").unwrap();
    wq.borrow_mut().set_globals(globals);

    let make_comp_with_maya = |vm: &mut Vm, name: &str| {
        let c = vm.instantiate(ai_cls, name).unwrap();
        let rec = vm.instantiate(mti_cls, &format!("{name}_Rec")).unwrap();
        set_prop(vm, rec, "Target", Value::Object(Some(maya)));
        set_prop(vm, c, "Targets", Value::array(vec![Value::Object(Some(rec))]));
        c
    };

    // 1. Cooked archetype-inherited skipped Owner tag (`is_skipped` is false, `is_skipped_or_inherited` is true!).
    let mind_inherited = vm
        .defs
        .find(
            &mut vm.space,
            &ow_core::ObjectPath::parse("GD_FrtSolR2.Mind_InheritsSkippedOwner").unwrap(),
        )
        .unwrap()
        .unwrap();
    let owner_prop = vm.space.prop(mind_cls, "Owner").unwrap();
    assert!(!vm.defs.is_skipped(&vm.space, mind_inherited, owner_prop));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, mind_inherited, owner_prop));
    let child_arch_skip = make_comp_with_maya(&mut vm, "ChildArchSkip");
    set_prop(&mut vm, child_arch_skip, "AI", Value::Object(Some(mind_inherited)));
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(
        vm.call(f_rm, Some(child_arch_skip), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("skipped"), "expected inherited skipped Owner refusal, got {}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 2. Cooked PopulationMaster with skipped nested LoadedOpportunity inside OpportunityList struct element.
    let pm_nested_skip = vm
        .defs
        .find(
            &mut vm.space,
            &ow_core::ObjectPath::parse("GD_FrtSolR2.PopMaster_NestedSkipped").unwrap(),
        )
        .unwrap()
        .unwrap();
    set_prop(&mut vm, globals, "ThePopulationMaster", Value::Object(Some(pm_nested_skip)));
    let child_nested = make_comp_with_maya(&mut vm, "ChildNestedSkip");
    let mind_nested = vm.instantiate(mind_cls, "MindNestedSkip").unwrap();
    set_prop(&mut vm, mind_nested, "AIComponent", Value::Object(Some(child_nested)));
    set_prop(&mut vm, mind_nested, "PopulationOpportunityIndex", Value::Int(0));
    set_prop(&mut vm, child_nested, "AI", Value::Object(Some(mind_nested)));
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(
        vm.call(f_rm, Some(child_nested), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("skipped"), "expected nested OpportunityList skip refusal, got {}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // 3. Static array `Pad[3]` preceding `LoadedOpportunity` (slot 3, not field ordinal 1) in `OpportunityList`.
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let pad_name = vm.space.names.intern("Pad");
    let loaded_name = vm.space.names.intern("LoadedOpportunity");
    let padded_sid = vm
        .space
        .classes
        .define_struct(
            "Toy.PaddedOpportunityTracker",
            None,
            vec![
                ow_object::layout::PropertyDecl::new(pad_name, PropKind::Int).with_array_dim(3),
                ow_object::layout::PropertyDecl::new(loaded_name, PropKind::Object { class: actor_cls }),
            ],
        )
        .unwrap();
    let (loaded_slot, _) = vm
        .space
        .classes
        .struct_layout(padded_sid)
        .unwrap()
        .field(loaded_name)
        .unwrap();
    assert_eq!(loaded_slot, 3, "Pad[3] must place LoadedOpportunity at slot 3");
    let padded_pm_cls = vm
        .space
        .classes
        .define(
            "Toy.PaddedPopulationMaster",
            Some(pop_cls),
            vec![ow_object::layout::PropertyDecl::new(
                vm.space.names.intern("OpportunityList"),
                PropKind::Array(Box::new(PropKind::Struct(padded_sid))),
            )],
        )
        .unwrap();
    let pm_padded = vm.instantiate(padded_pm_cls, "PopMasterPadded").unwrap();
    let den = vm.instantiate(den_cls, "DenPadded").unwrap();
    let den_comp = vm.instantiate(ai_cls, "DenPaddedComp").unwrap();
    set_prop(&mut vm, den, "AIComponent", Value::Object(Some(den_comp)));
    let mut tracker_val = vm.space.classes.struct_layout(padded_sid).unwrap().zero().clone();
    if let Some(sv) = tracker_val.struct_mut() {
        sv.fields[loaded_slot as usize] = Value::Object(Some(den));
    }
    set_prop(&mut vm, pm_padded, "OpportunityList", Value::array(vec![tracker_val]));
    set_prop(&mut vm, globals, "ThePopulationMaster", Value::Object(Some(pm_padded)));
    let w0 = vm.space.heap.committed_writes();
    expect_not_yet(
        vm.call(f_rm, Some(child_nested), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);
    set_prop(&mut vm, globals, "ThePopulationMaster", Value::Object(None));

    // 4. Standalone initialized AIComponent with bound MyBlackboard -> NOT parent delegation; removes Maya cleanly!
    let bb = vm.instantiate(bb_cls, "StandaloneBB").unwrap();
    let standalone_bb = make_comp_with_maya(&mut vm, "StandaloneWithBB");
    set_prop(&mut vm, standalone_bb, "MyBlackboard", Value::Object(Some(bb)));
    assert_eq!(vm.call(f_rm, Some(standalone_bb), vec![Value::Object(None)]).unwrap().ret, Value::None);
    assert_eq!(
        vm.call(f_rm, Some(standalone_bb), vec![Value::Object(Some(maya))]).unwrap().ret,
        Value::None
    );
    assert_eq!(get_prop(&vm, standalone_bb, "Targets"), Value::array(vec![]));

    // 5. Target == None on standalone component with skipped CurrentTarget/Targets -> write-free no-op;
    //    non-null Target on the same component still refuses write-free NotRead!
    let comp_skipped_local = vm
        .defs
        .find(
            &mut vm.space,
            &ow_core::ObjectPath::parse("GD_FrtSolR2.Comp_SkippedLocal").unwrap(),
        )
        .unwrap()
        .unwrap();
    let w0 = vm.space.heap.committed_writes();
    assert_eq!(
        vm.call(f_rm, Some(comp_skipped_local), vec![Value::Object(None)]).unwrap().ret,
        Value::None
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);
    let n = expect_not_yet(
        vm.call(f_rm, Some(comp_skipped_local), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("skipped"), "expected skipped local CurrentTarget/Targets refusal, got {}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0);

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r3 regression test: runtime AI components constructed via `instantiate_from_defaults` (as combat does in
/// `hit.rs`) must preserve skipped-tag provenance copied from their class default object (`Default__WillowAIComponent`),
/// so a skipped `CurrentTarget` on the CDO causes `ForceRemoveTarget(Maya)` to refuse with `NotRead` and zero writes
/// instead of trusting the zeroed `None` default and committing removal. `ParityMode::Reference` remains untouched.
#[test]
fn force_remove_target_preserves_skipped_cdo_taint_through_instantiate_from_defaults() {
    let dir = temp_dir("force-remove-cdo-taint-r3");
    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "Base", 0, actor);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "DrivenVehicle", 0, pawn);
        let _actor_comp = t.class("ActorComponent", obj);
        t.build()
    };
    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "ArrayProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let actor_comp = t.p.add_import("Core", "Class", eng_pkg, "ActorComponent");

        let mti = t.class("MindTargetInfo", obj);
        t.prop("Object", mti, "Target", 0, actor);

        let ai_comp = t.class("AIComponent", actor_comp);
        t.prop("Object", ai_comp, "AI", 0, obj);
        t.prop("Object", ai_comp, "CurrentTarget", 0, actor);
        ow_package::testkit::reflect::toy_array_of(&mut t, ai_comp, "Targets", "Object", mti);
        native_fn(&mut t, ai_comp, "ForceRemoveTarget", &[("Object", "Target", 0, actor)], None);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let pawn = t.p.add_import("Core", "Class", eng_pkg, "Pawn");
        let ai_comp = t.p.add_import("Core", "Class", gbx_pkg, "AIComponent");
        let _wpp = t.class("WillowPlayerPawn", pawn);
        let willow_ai = t.class("WillowAIComponent", ai_comp);
        // Synthetic CDO with a malformed/skipped `CurrentTarget` tag (ordinary 4-byte CDO prefix).
        let mut cdo_body = ow_package::testkit::ints(&[0]);
        cdo_body.extend(t.p.tag("CurrentTarget", "ObjectProperty", &[0x01]));
        cdo_body.extend_from_slice(&t.none);
        t.p.add_export(willow_ai, "Default__WillowAIComponent", cdo_body);
        t.build()
    };

    // Off mode: `instantiate_from_defaults` preserves CDO skipped taint -> `ForceRemoveTarget(Maya)` refuses NotRead
    // with zero writes and leaves `Targets` untouched.
    let defs_off = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs_off,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).unwrap();
    register(&mut vm).unwrap();

    let willow_ai_cls = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let wpp_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let mti_cls = vm.find_class("GearboxFramework.MindTargetInfo").unwrap();
    let f_rm = vm.find_function(FORCE_REMOVE_TARGET).unwrap();

    let comp = ow_vm::interp::instantiate_from_defaults(&mut vm, willow_ai_cls).unwrap();
    assert_eq!(vm.space.heap.get(comp).unwrap().archetype, None, "heap.archetype stays None");
    let current_target_prop = vm.space.prop(willow_ai_cls, "CurrentTarget").unwrap();
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, comp, current_target_prop),
        "runtime component must inherit skipped CurrentTarget taint from its CDO"
    );
    assert_eq!(get_prop(&vm, comp, "CurrentTarget"), Value::Object(None));

    let maya = vm.instantiate(wpp_cls, "Maya").unwrap();
    let rec = vm.instantiate(mti_cls, "RecMaya").unwrap();
    set_prop(&mut vm, rec, "Target", Value::Object(Some(maya)));
    set_prop(&mut vm, comp, "Targets", Value::array(vec![Value::Object(Some(rec))]));

    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(
        vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("CurrentTarget") && n.what.contains("skipped"), "got {}", n.what);
    assert_eq!(vm.space.heap.committed_writes(), w0, "refusal must be write-free");
    assert_eq!(get_prop(&vm, comp, "Targets"), Value::array(vec![Value::Object(Some(rec))]));

    // Reference mode: untouched (`inherit_skipped_taints` is a no-op in Reference).
    let defs_ref = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Reference,
    )
    .unwrap();
    let mut vm_ref = Vm::new(
        ObjectSpace::new(),
        defs_ref,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Reference,
    );
    let ref_cls = vm_ref.find_class("WillowGame.WillowAIComponent").unwrap();
    let ref_comp = ow_vm::interp::instantiate_from_defaults(&mut vm_ref, ref_cls).unwrap();
    let ref_prop = vm_ref.space.prop(ref_cls, "CurrentTarget").unwrap();
    assert!(!vm_ref.defs.is_skipped_or_inherited(&vm_ref.space, ref_comp, ref_prop));

    drop(vm);
    drop(vm_ref);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r4 Finding 1: script `New` with a template copies non-transient slots from the template, transient slots from
/// the CDO, and overwrites `ObjectArchetype` with the template. Per-slot taint must match the actual source of each
/// slot — never inheriting a template's skipped transient taint or missing a CDO's skipped transient taint, and
/// keeping `ObjectArchetype` clean.
#[test]
fn script_new_with_template_tracks_per_slot_taint_from_template_vs_cdo() {
    use ow_object::layout::PropertyDecl;
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::script::{Asm, Param};

    let dir = temp_dir("script-new-template-taint-r4");
    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        t.prop("Object", obj, "ObjectArchetype", 0, obj);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "Base", 0, actor);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "DrivenVehicle", 0, pawn);
        let _actor_comp = t.class("ActorComponent", obj);
        t.build()
    };
    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "ArrayProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let actor_comp = t.p.add_import("Core", "Class", eng_pkg, "ActorComponent");

        let mti = t.class("MindTargetInfo", obj);
        t.prop("Object", mti, "Target", 0, actor);

        let ai_comp = t.class("AIComponent", actor_comp);
        t.prop("Object", ai_comp, "AI", 0, obj);
        t.prop("Object", ai_comp, "CurrentTarget", 0, actor);
        t.prop("Object", ai_comp, "TransientFromCdo", PropertyDecl::TRANSIENT, actor);
        t.prop("Object", ai_comp, "TransientCleanCdo", PropertyDecl::TRANSIENT, actor);
        toy_array_of(&mut t, ai_comp, "Targets", "Object", mti);
        native_fn(&mut t, ai_comp, "ForceRemoveTarget", &[("Object", "Target", 0, actor)], None);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let pawn = t.p.add_import("Core", "Class", eng_pkg, "Pawn");
        let ai_comp = t.p.add_import("Core", "Class", gbx_pkg, "AIComponent");
        let _wpp = t.class("WillowPlayerPawn", pawn);
        let willow_ai_at = t.p.next_export();
        let spec = ClassBodySpec::new(ai_comp, obj, willow_ai_at + 1);
        let willow_ai_body = class_body(&mut t.p, &spec);
        let mut willow_ai_exp = Export::new(0, "WillowAIComponent", willow_ai_body);
        willow_ai_exp.super_ = ai_comp;
        let willow_ai = t.p.add_export_with(willow_ai_exp);
        // CDO (export `willow_ai_at + 1`) skips `TransientFromCdo`, keeps `CurrentTarget` and `TransientCleanCdo` clean.
        let mut cdo_body = ow_package::testkit::ints(&[0]);
        cdo_body.extend(t.p.tag("TransientFromCdo", "ObjectProperty", &[0x01]));
        cdo_body.extend_from_slice(&t.none);
        assert_eq!(t.p.add_export(willow_ai, "Default__WillowAIComponent", cdo_body), willow_ai_at + 1);
        let factory = t.class("TplFactory", obj);
        // Script function: return new(None) class'WillowAIComponent'(Tpl);
        t.function(
            factory,
            "MakeFromTpl",
            &[Param {
                kind: "Object".to_string(),
                name: "Tpl".to_string(),
                flags: 0,
                type_ref: obj,
            }],
            Some(("Object", willow_ai)),
            &[],
            &FunctionSpec::new(0x0002_0000, "MakeFromTpl"),
            |ids| {
                let mut a = Asm::new();
                a.stmt()
                    .raw(&[0x04, 0x11, 0x2A, 0x25, 0x25, 0x20])
                    .reference(willow_ai)
                    .local(ids.get("Tpl"));
                a.end();
                Some(a)
            },
        );
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let willow_pkg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let willow_ai = t.p.add_import("Core", "Class", willow_pkg, "WillowAIComponent");

        // Template A: skips `ObjectArchetype`, `CurrentTarget`, and `TransientCleanCdo` (8-byte ActorComponent prefix).
        let mut tpl_a = ow_package::testkit::ints(&[0, 0]);
        tpl_a.extend(t.p.tag("ObjectArchetype", "ObjectProperty", &[0x01]));
        tpl_a.extend(t.p.tag("CurrentTarget", "ObjectProperty", &[0x01]));
        tpl_a.extend(t.p.tag("TransientCleanCdo", "ObjectProperty", &[0x01]));
        tpl_a.extend_from_slice(&t.none);
        t.p.add_export(willow_ai, "Tpl_Mixed", tpl_a);

        // Template B: cleanly overrides `TransientFromCdo` (so template is clean on it, CDO is tainted on it),
        // and skips `TransientCleanCdo` (so template is tainted on it, CDO is clean on it); `CurrentTarget` is clean.
        let mut tpl_b = ow_package::testkit::ints(&[0, 0]);
        tpl_b.extend(t.p.tag("TransientFromCdo", "ObjectProperty", &0i32.to_le_bytes()));
        tpl_b.extend(t.p.tag("TransientCleanCdo", "ObjectProperty", &[0x01]));
        tpl_b.extend_from_slice(&t.none);
        t.p.add_export(willow_ai, "Tpl_CleanCurrent", tpl_b);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
            ("GD_TplR4.upk", data.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).unwrap();
    register(&mut vm).unwrap();

    let willow_ai_cls = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let factory_cls = vm.find_class("WillowGame.TplFactory").unwrap();
    let wpp_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let mti_cls = vm.find_class("GearboxFramework.MindTargetInfo").unwrap();
    let f_make = vm.find_function("WillowGame.TplFactory.MakeFromTpl").unwrap();
    let f_rm = vm.find_function(FORCE_REMOVE_TARGET).unwrap();
    let factory = vm.instantiate(factory_cls, "Factory").unwrap();

    let p_arch = vm.space.prop(willow_ai_cls, "ObjectArchetype").unwrap();
    let p_ct = vm.space.prop(willow_ai_cls, "CurrentTarget").unwrap();
    let p_tr_cdo = vm.space.prop(willow_ai_cls, "TransientFromCdo").unwrap();
    let p_tr_clean = vm.space.prop(willow_ai_cls, "TransientCleanCdo").unwrap();

    // Load both templates (also builds `Default__WillowAIComponent` so `template_preflight` sees it).
    let tpl_a = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_TplR4.Tpl_Mixed").unwrap())
        .unwrap()
        .unwrap();
    let tpl_b = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_TplR4.Tpl_CleanCurrent").unwrap())
        .unwrap()
        .unwrap();

    // Verify template taint states before `New`:
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, tpl_a, p_arch));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, tpl_a, p_ct));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, tpl_a, p_tr_clean));
    assert!(!vm.defs.is_skipped_or_inherited(&vm.space, tpl_b, p_tr_cdo));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, tpl_b, p_tr_clean));

    // Case 1: `New` from `tpl_a`:
    // - `CurrentTarget` (non-transient) comes from `tpl_a` -> TAINTED (refuses `ForceRemoveTarget`).
    // - `TransientFromCdo` (transient) comes from CDO -> TAINTED.
    // - `TransientCleanCdo` (transient) comes from CDO (clean!) -> CLEAN (NOT tainted by `tpl_a`).
    // - `ObjectArchetype` explicitly overwritten with `tpl_a` -> CLEAN!
    let Value::Object(Some(copy_a)) = vm
        .call(f_make, Some(factory), vec![Value::Object(Some(tpl_a))])
        .unwrap()
        .ret
    else {
        panic!("expected object from MakeFromTpl");
    };
    assert_eq!(vm.space.heap.get(copy_a).unwrap().archetype, Some(tpl_a));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, copy_a, p_ct));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, copy_a, p_tr_cdo));
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, copy_a, p_tr_clean),
        "transient slot copied from clean CDO must NOT inherit taint from template"
    );
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, copy_a, p_arch),
        "explicitly overwritten ObjectArchetype must stay clean"
    );

    let maya = vm.instantiate(wpp_cls, "Maya").unwrap();
    let rec_a = vm.instantiate(mti_cls, "RecA").unwrap();
    set_prop(&mut vm, rec_a, "Target", Value::Object(Some(maya)));
    set_prop(&mut vm, copy_a, "Targets", Value::array(vec![Value::Object(Some(rec_a))]));
    let w0 = vm.space.heap.committed_writes();
    let n = expect_not_yet(
        vm.call(f_rm, Some(copy_a), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("CurrentTarget") && n.what.contains("skipped"));
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Case 2: `New` from `tpl_b`:
    // - `TransientFromCdo` (transient) comes from CDO (tainted!), even though `tpl_b` cleanly overrode it -> TAINTED!
    // - `TransientCleanCdo` (transient) comes from CDO (clean!) -> CLEAN!
    // - `CurrentTarget` (non-transient) comes from `tpl_b` (clean!) -> CLEAN (`ForceRemoveTarget` succeeds!).
    let Value::Object(Some(copy_b)) = vm
        .call(f_make, Some(factory), vec![Value::Object(Some(tpl_b))])
        .unwrap()
        .ret
    else {
        panic!("expected object from MakeFromTpl");
    };
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, copy_b, p_tr_cdo),
        "transient slot copied from tainted CDO must be tainted even when template overrode it cleanly"
    );
    assert!(!vm.defs.is_skipped_or_inherited(&vm.space, copy_b, p_tr_clean));
    assert!(!vm.defs.is_skipped_or_inherited(&vm.space, copy_b, p_ct));

    let rec_b = vm.instantiate(mti_cls, "RecB").unwrap();
    set_prop(&mut vm, rec_b, "Target", Value::Object(Some(maya)));
    set_prop(&mut vm, copy_b, "Targets", Value::array(vec![Value::Object(Some(rec_b))]));
    vm.call(f_rm, Some(copy_b), vec![Value::Object(Some(maya))]).unwrap();
    assert_eq!(get_prop(&vm, copy_b, "Targets"), Value::array(vec![]));

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r4 Finding 2: a successful whole-property write (`Heap::write` / empty-path `Heap::write_in`) clears inherited
/// skipped taint on that property so subsequent checks (including `ForceRemoveTarget` and `Owner`-overwriting
/// attachment) proceed cleanly, whereas failed writes, partial sub-field writes, and single-element writes into a
/// static array retain the taint.
#[test]
fn force_remove_target_whole_write_clears_inherited_taint_while_partial_or_failed_keeps_it() {
    use ow_object::heap::Step;

    let dir = temp_dir("whole-write-clears-taint-r4");
    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "Base", 0, actor);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "DrivenVehicle", 0, pawn);
        let actor_comp = t.class("ActorComponent", obj);
        t.prop("Object", actor_comp, "Owner", 0, actor);
        t.build()
    };
    let gbx = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "IntProperty",
            "ObjectProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        let actor_comp = t.p.add_import("Core", "Class", eng_pkg, "ActorComponent");

        let mti = t.class("MindTargetInfo", obj);
        t.prop("Object", mti, "Target", 0, actor);

        let pair_s = toy_struct(&mut t, 0, "ToyPair", None);
        t.prop("Int", pair_s, "A", 0, 0);
        t.prop("Int", pair_s, "B", 0, 0);

        let ai_comp = t.class("AIComponent", actor_comp);
        t.prop("Object", ai_comp, "AI", 0, obj);
        t.prop("Object", ai_comp, "CurrentTarget", 0, actor);
        t.prop("Struct", ai_comp, "SubBox", 0, pair_s);
        // Static array `StaticArr[2]` (dim = 2) and static array of dynamic arrays `StaticDynArr[2]` (dim = 2, Array<Int>):
        let int_prop_cls = t.p.add_import("Core", "Class", 0, "IntProperty");
        let mut arr_exp = Export::new(
            int_prop_cls,
            "StaticArr",
            ow_package::testkit::reflect::property_payload(&t.none, 2, 0, &[]),
        );
        arr_exp.outer = ai_comp;
        t.p.add_export_with(arr_exp);
        let dyn_arr_idx = t.p.next_export();
        let arr_prop_cls = t.p.add_import("Core", "Class", 0, "ArrayProperty");
        let mut dyn_arr_exp = Export::new(
            arr_prop_cls,
            "StaticDynArr",
            ow_package::testkit::reflect::property_payload(&t.none, 2, 0, &(dyn_arr_idx + 1).to_le_bytes()),
        );
        dyn_arr_exp.outer = ai_comp;
        assert_eq!(t.p.add_export_with(dyn_arr_exp), dyn_arr_idx);
        t.prop("Int", dyn_arr_idx, "StaticDynArr", 0, 0);
        toy_array_of(&mut t, ai_comp, "Targets", "Object", mti);
        native_fn(&mut t, ai_comp, "ForceRemoveTarget", &[("Object", "Target", 0, actor)], None);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let pawn = t.p.add_import("Core", "Class", eng_pkg, "Pawn");
        let ai_comp = t.p.add_import("Core", "Class", gbx_pkg, "AIComponent");
        let _wpp = t.class("WillowPlayerPawn", pawn);
        let willow_ai = t.class("WillowAIComponent", ai_comp);
        let mut cdo_body = ow_package::testkit::ints(&[0]);
        cdo_body.extend(t.p.tag("CurrentTarget", "ObjectProperty", &[0x01]));
        cdo_body.extend(t.p.tag("Owner", "ObjectProperty", &[0x01]));
        cdo_body.extend(t.p.struct_tag("SubBox", "ToyPair", &[0x01]));
        cdo_body.extend(t.p.tag("StaticArr", "IntProperty", &[0x01]));
        cdo_body.extend(t.p.tag("StaticDynArr", "ArrayProperty", &[0x01]));
        cdo_body.extend_from_slice(&t.none);
        t.p.add_export(willow_ai, "Default__WillowAIComponent", cdo_body);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).unwrap();
    register(&mut vm).unwrap();

    let willow_ai_cls = vm.find_class("WillowGame.WillowAIComponent").unwrap();
    let wpp_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let mti_cls = vm.find_class("GearboxFramework.MindTargetInfo").unwrap();
    let f_rm = vm.find_function(FORCE_REMOVE_TARGET).unwrap();

    let comp = ow_vm::interp::instantiate_from_defaults(&mut vm, willow_ai_cls).unwrap();
    let p_ct = vm.space.prop(willow_ai_cls, "CurrentTarget").unwrap();
    let p_owner = vm.space.prop(willow_ai_cls, "Owner").unwrap();
    let p_box = vm.space.prop(willow_ai_cls, "SubBox").unwrap();
    let p_arr = vm.space.prop(willow_ai_cls, "StaticArr").unwrap();
    let p_dyn_arr = vm.space.prop(willow_ai_cls, "StaticDynArr").unwrap();

    assert!(vm.defs.is_skipped_or_inherited(&vm.space, comp, p_ct));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, comp, p_owner));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, comp, p_box));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, comp, p_arr));
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, comp, p_dyn_arr));

    // 1. Failed whole-property write (wrong type) -> taint MUST be retained!
    assert!(vm.space.write(comp, PropAddr::scalar(p_ct), Value::Int(42)).is_err());
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, comp, p_ct),
        "failed write must not clear taint"
    );

    // 2. Partial sub-field write (`write_in` with non-empty path) -> taint MUST be retained!
    let PropKind::Struct(pair_sid) = vm.space.classes.decl(p_box).unwrap().kind else {
        panic!("expected struct kind for SubBox");
    };
    let a_name = vm.space.names.intern("A");
    let (a_slot, _) = vm
        .space
        .classes
        .struct_layout(pair_sid)
        .unwrap()
        .field(a_name)
        .unwrap();
    vm.space
        .write_in(comp, PropAddr::scalar(p_box), &[Step::Field(a_slot)], Value::Int(7))
        .unwrap();
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, comp, p_box),
        "partial struct field write must retain taint"
    );

    // 3. Single-element write into a static array (`dim == 2`) — including a static array of dynamic arrays —
    //    MUST retain taint (slots `1..array_dim` remain untouched)!
    vm.space
        .write(comp, PropAddr { prop: p_arr, index: 0 }, Value::Int(5))
        .unwrap();
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, comp, p_arr),
        "single-element static array write must retain taint"
    );
    vm.space
        .write(comp, PropAddr { prop: p_dyn_arr, index: 0 }, Value::array(vec![Value::Int(1)]))
        .unwrap();
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, comp, p_dyn_arr),
        "element-0 write to a static array of dynamic arrays must retain taint"
    );

    // 4. Successful whole-property writes to `CurrentTarget` and `Owner` clear inherited taints ->
    //    `ForceRemoveTarget(Maya)` refuses while either is still tainted, then succeeds once both are cleared!
    let maya = vm.instantiate(wpp_cls, "Maya").unwrap();
    let rec = vm.instantiate(mti_cls, "RecMaya").unwrap();
    set_prop(&mut vm, rec, "Target", Value::Object(Some(maya)));
    set_prop(&mut vm, comp, "Targets", Value::array(vec![Value::Object(Some(rec))]));
    expect_not_yet(
        vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );

    vm.space
        .write(comp, PropAddr::scalar(p_ct), Value::Object(None))
        .unwrap();
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, comp, p_ct),
        "successful whole-property write must clear inherited CurrentTarget taint"
    );
    // `Owner` is still tainted, so `ForceRemoveTarget` still refuses write-free on `Owner` until `Owner` is written.
    let n = expect_not_yet(
        vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap_err(),
        Missing::NotRead,
    );
    assert!(n.what.contains("Owner") && n.what.contains("skipped"), "got {}", n.what);

    // Whole-property write to `Owner` (as `component_attach::apply` performs) clears `Owner` taint too -> succeeds!
    vm.space
        .write(comp, PropAddr::scalar(p_owner), Value::Object(None))
        .unwrap();
    assert!(!vm.defs.is_skipped_or_inherited(&vm.space, comp, p_owner));
    vm.call(f_rm, Some(comp), vec![Value::Object(Some(maya))]).unwrap();
    assert_eq!(get_prop(&vm, comp, "Targets"), Value::array(vec![]));

    // 5. Empty-path `write_in` to `SubBox` clears its inherited taint.
    let box_val = vm.space.read(comp, PropAddr::scalar(p_box)).unwrap().clone();
    vm.space
        .write_in(comp, PropAddr::scalar(p_box), &[], box_val)
        .unwrap();
    assert!(!vm.defs.is_skipped_or_inherited(&vm.space, comp, p_box));

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r4 Finding 3: `hit::instantiate_copy` decodes through a fresh `DecodeState` and must publish combined CDO +
/// export decode taints in stream order onto the returned object in `ParityMode::Off` while leaving
/// `ParityMode::Reference` untouched.
#[test]
fn hit_instantiate_copy_preserves_cdo_and_export_decode_taints() {
    let dir = temp_dir("hit-instantiate-copy-taint-r4");
    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "Owner", 0, actor);
        t.prop("Object", actor, "PropCdoSkip", 0, obj);
        t.prop("Object", actor, "PropExportSkip", 0, obj);
        t.prop("Object", actor, "PropCdoOverridden", 0, obj);
        // CDO skips `PropCdoSkip` and `PropCdoOverridden`.
        let mut cdo = ow_package::testkit::ints(&[0]);
        cdo.extend(t.p.tag("PropCdoSkip", "ObjectProperty", &[0x01]));
        cdo.extend(t.p.tag("PropCdoOverridden", "ObjectProperty", &[0x01]));
        cdo.extend_from_slice(&t.none);
        t.p.add_export(actor, "Default__Actor", cdo);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let actor = t.p.add_import("Core", "Class", eng_pkg, "Actor");
        // Export skips `PropExportSkip` and cleanly overrides `PropCdoOverridden` with None (0i32).
        let mut body = ow_package::testkit::ints(&[0]);
        body.extend(t.p.tag("PropExportSkip", "ObjectProperty", &[0x01]));
        body.extend(t.p.tag("PropCdoOverridden", "ObjectProperty", &0i32.to_le_bytes()));
        body.extend_from_slice(&t.none);
        t.p.add_export(actor, "Pawn_ArchCopy", body);
        t.build()
    };

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Engine.upk", eng.as_slice()), ("GD_CopyR4.upk", data.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            mode,
        );
        let made = crate::hit::instantiate_copy(&mut vm, "GD_CopyR4", "GD_CopyR4.Pawn_ArchCopy")
            .unwrap()
            .expect("export must instantiate");
        let cls = vm.space.heap.get(made).unwrap().class;
        let p_cdo = vm.space.prop(cls, "PropCdoSkip").unwrap();
        let p_exp = vm.space.prop(cls, "PropExportSkip").unwrap();
        let p_ovr = vm.space.prop(cls, "PropCdoOverridden").unwrap();

        if mode == ParityMode::Off {
            assert!(
                vm.defs.is_skipped_or_inherited(&vm.space, made, p_cdo),
                "CDO skipped taint must propagate onto instantiate_copy result"
            );
            assert!(
                vm.defs.is_skipped_or_inherited(&vm.space, made, p_exp),
                "export skipped taint must be recorded on instantiate_copy result"
            );
            assert!(
                !vm.defs.is_skipped_or_inherited(&vm.space, made, p_ovr),
                "export clean whole-slot override must clear CDO skipped taint"
            );
        } else {
            assert!(!vm.defs.is_skipped_or_inherited(&vm.space, made, p_cdo));
            assert!(!vm.defs.is_skipped_or_inherited(&vm.space, made, p_exp));
            assert!(!vm.defs.is_skipped_or_inherited(&vm.space, made, p_ovr));
        }
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r4 Finding 4: `combat_music_manager`'s resident-CDO slot-copy branch propagates CDO skipped taints onto the new
/// manager while whole-property writes (`CombatMusicParams`) clear taint on the overwritten slot.
#[test]
fn combat_music_manager_resident_cdo_propagates_skipped_taint() {
    let dir = temp_dir("combat-music-cdo-taint-r4");
    let eng = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let obj = t.class("Object", 0);
        let _actor = t.class("Actor", obj);
        t.build()
    };
    let gbx = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let gdef_cls = t.class("GearboxGlobalsDefinition", obj);
        let globals_cls = t.class("GearboxGlobals", obj);
        t.prop("Object", globals_cls, "TheGlobalsDefinition", 0, gdef_cls);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let gbx_pkg = t.p.add_import("Core", "Package", 0, "GearboxFramework");
        let obj = t.p.add_import("Core", "Class", eng_pkg, "Object");
        let gdef_cls = t.p.add_import("Core", "Class", gbx_pkg, "GearboxGlobalsDefinition");
        let params_cls = t.class("CombatMusicParameters", obj);
        let wgdef_cls = t.class("GlobalsDefinition", gdef_cls);
        t.prop("Object", wgdef_cls, "CombatMusicProperties", 0, params_cls);
        let mgr_cls = t.class("CombatMusicManager", obj);
        t.prop("Object", mgr_cls, "CombatMusicParams", 0, params_cls);
        t.prop("Object", mgr_cls, "ExtraRef", 0, obj);
        let game_cls = t.class("WillowGameInfo", obj);
        t.prop("Object", game_cls, "GlobalCombatMusicManager", 0, mgr_cls);
        // CDO skips both `ExtraRef` and `CombatMusicParams`.
        let mut cdo = ow_package::testkit::ints(&[0]);
        cdo.extend(t.p.tag("ExtraRef", "ObjectProperty", &[0x01]));
        cdo.extend(t.p.tag("CombatMusicParams", "ObjectProperty", &[0x01]));
        cdo.extend_from_slice(&t.none);
        t.p.add_export(mgr_cls, "Default__CombatMusicManager", cdo);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("GearboxFramework.upk", gbx.as_slice()),
            ("WillowGame.upk", willow.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let wq = ow_world::query::install(&mut vm).unwrap();
    let globals_cls = vm.find_class("GearboxFramework.GearboxGlobals").unwrap();
    let _gdef_cls = vm.find_class("GearboxFramework.GearboxGlobalsDefinition").unwrap();
    let wgdef_cls = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
    let game_cls = vm.find_class("WillowGame.WillowGameInfo").unwrap();
    let mgr_cls = vm.find_class("WillowGame.CombatMusicManager").unwrap();
    let globals = vm.instantiate(globals_cls, "Globals").unwrap();
    let wgdef = vm.instantiate(wgdef_cls, "WGlobalsDef").unwrap();
    set_prop(&mut vm, globals, "TheGlobalsDefinition", Value::Object(Some(wgdef)));
    wq.borrow_mut().set_globals(globals);
    // Ensure `Default__CombatMusicManager` is already resident so `combat_music_manager` hits the `Some(default)` branch.
    let _cdo = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Default__CombatMusicManager").unwrap())
        .unwrap()
        .unwrap();
    let game = vm.instantiate(game_cls, "Game").unwrap();
    let mgr = crate::combat_music::combat_music_manager(&mut vm, game).unwrap();

    let p_extra = vm.space.prop(mgr_cls, "ExtraRef").unwrap();
    let p_params = vm.space.prop(mgr_cls, "CombatMusicParams").unwrap();
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, mgr, p_extra),
        "resident-CDO slot copy in combat_music_manager must propagate CDO skipped taint"
    );
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, mgr, p_params),
        "whole-property write to CombatMusicParams must clear inherited taint"
    );

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}
