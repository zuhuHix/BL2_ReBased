//! Phase 2B verification: Unified VM-native generic multi-sublevel `KismetRuntime` + `MatineeRuntime` +
//! `DialogSystem` (`AkEvent.ShortId`) integration, `GameplayStepReply` forwarding, `ParityMode::Reference`
//! invariance, and real-install 180+ frame E2E proof across `Glacial_P`, `SouthernShelf_P`, and `Sanctuary_P`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room: zero embedded game payloads, zero verbatim dialogue,
//! zero hardcoded coordinates (`AGENTS.md` Rules 1, 7, 9). All live runtime behaviors are **UNVERIFIED** against
//! the running `Borderlands2.exe`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use ow_assets::localization::SubtitleCatalog;
use ow_assets::wwise::WwiseVoCatalog;
use ow_attr::AttributeSystem;
use ow_core::{NotYet, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::dialog::read_ak_event_info;
use ow_mission::kismet::{
    KISMET_DIAG_OVERFLOW_KEY, KismetRuntimeDiagnostics, MAX_KISMET_DIAG_KEYS, MAX_KISMET_IMPULSES_PER_TICK,
};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::store::PackageStore;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::world::{SequenceBringupEvent, World, notify_level_sequence_bringup};

use ow_host::movement::collide::CollisionWorld;
use ow_host::nav::NavMap;
use ow_host::play::world_sync::{GameplayStep, GameplayStepRequest, GameplayWorld};
use ow_host::weapon::Gun;
use ow_host::world::kismet_runtime::{
    KismetRuntime, MAX_KISMET_TIMER_SEC, install_kismet_runtime, kismet_runtime_of, take_frame_outputs,
};
use ow_host::world::matinee::MatineeRuntime;
use ow_host::world::{build_installed, play_balance, register_host_off_packs};

// ---------------------------------------------------------------------------------------------------------------
// Synthetic Schema Helpers (Rule 9: invented values only)
// ---------------------------------------------------------------------------------------------------------------

fn define_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
    let decls = fields
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

fn define_class(
    space: &mut ObjectSpace,
    path: &str,
    super_class: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls = props
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space.classes.define(path, super_class, decls).unwrap()
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm
        .space
        .prop(cls, name)
        .unwrap_or_else(|| panic!("class missing property {name}"));
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm
        .space
        .prop(cls, name)
        .unwrap_or_else(|| panic!("class missing property {name}"));
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

struct SyntheticKismetTypes {
    vec_ty: StructId,
    rot_ty: StructId,
    color_ty: StructId,
    in_link_ty: StructId,
    out_target_ty: StructId,
    out_link_ty: StructId,
    var_link_ty: StructId,
    event_key_ty: StructId,
    dialog_event_ty: StructId,
    talk_data_ty: StructId,
    actor_cls: ClassId,
    world_info_cls: ClassId,
    seq_cls: ClassId,
    level_loaded_cls: ClassId,
    remote_ev_cls: ClassId,
    seq_activated_cls: ClassId,
    touch_ev_cls: ClassId,
    used_ev_cls: ClassId,
    finish_seq_cls: ClassId,
    delay_cls: ClassId,
    gate_cls: ClassId,
    switch_cls: ClassId,
    activate_remote_cls: ClassId,
    set_bool_cls: ClassId,
    set_int_cls: ClassId,
    compare_bool_cls: ClassId,
    compare_int_cls: ClassId,
    camera_fade_cls: ClassId,
    toggle_hidden_cls: ClassId,
    teleport_cls: ClassId,
    log_cls: ClassId,
    interp_cls: ClassId,
    interp_data_cls: ClassId,
    interp_group_cls: ClassId,
    interp_track_event_cls: ClassId,
    trigger_dialog_cls: ClassId,
    dialog_group_cls: ClassId,
    dialog_tag_cls: ClassId,
    dialog_name_tag_cls: ClassId,
    dialog_act_talk_cls: ClassId,
    ak_event_cls: ClassId,
    ai_scripted_cls: ClassId,
    pop_spawn_cls: ClassId,
    mission_update_cls: ClassId,
    var_bool_cls: ClassId,
    var_int_cls: ClassId,
    var_obj_cls: ClassId,
    var_named_cls: ClassId,
    var_ext_cls: ClassId,
}

fn build_synthetic_world(parity: ParityMode) -> (World, SyntheticKismetTypes) {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
    let vec_ty = define_struct(
        &mut space,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_ty = define_struct(
        &mut space,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let color_ty = define_struct(
        &mut space,
        "Core.Object.Color",
        &[
            ("R", PropKind::Byte { enum_: None }),
            ("G", PropKind::Byte { enum_: None }),
            ("B", PropKind::Byte { enum_: None }),
            ("A", PropKind::Byte { enum_: None }),
        ],
    );
    let physics_enum = space
        .classes
        .define_enum(
            "Engine.Actor.EPhysics",
            ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating", "PHYS_Interpolating"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();
    let actor_cls = define_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("bHidden", PropKind::Bool),
            ("bDeleteMe", PropKind::Bool),
            ("TickGroup", PropKind::Byte { enum_: None }),
            ("Physics", PropKind::Byte { enum_: Some(physics_enum) }),
            ("Role", PropKind::Byte { enum_: None }),
            ("RemoteRole", PropKind::Byte { enum_: None }),
            ("LifeSpan", PropKind::Float),
        ],
    );
    let world_info_cls = define_class(
        &mut space,
        "Engine.WorldInfo",
        Some(actor_cls),
        &[
            ("TimeDilation", PropKind::Float),
            ("TimeSeconds", PropKind::Float),
            ("RealTimeSeconds", PropKind::Float),
            ("DeltaSeconds", PropKind::Float),
        ],
    );

    let seq_obj_cls = define_class(&mut space, "Engine.SequenceObject", Some(obj_cls), &[]);
    let in_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpInputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let out_target_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty)))),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let var_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("LinkedVariables", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        ],
    );
    let seq_op_cls = define_class(
        &mut space,
        "Engine.SequenceOp",
        Some(seq_obj_cls),
        &[
            ("InputLinks", PropKind::Array(Box::new(PropKind::Struct(in_link_ty)))),
            ("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty)))),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
            ("ObjComment", PropKind::Str),
        ],
    );
    let seq_cls = define_class(
        &mut space,
        "Engine.Sequence",
        Some(seq_op_cls),
        &[(
            "SequenceObjects",
            PropKind::Array(Box::new(PropKind::Object { class: seq_obj_cls })),
        )],
    );
    let seq_event_cls = define_class(
        &mut space,
        "Engine.SequenceEvent",
        Some(seq_op_cls),
        &[
            ("bEnabled", PropKind::Bool),
            ("MaxTriggerCount", PropKind::Int),
            ("TriggerCount", PropKind::Int),
            ("ReTriggerDelay", PropKind::Float),
            ("Originator", PropKind::Object { class: obj_cls }),
        ],
    );
    let level_loaded_cls = define_class(&mut space, "Engine.SeqEvent_LevelLoaded", Some(seq_event_cls), &[]);
    let remote_ev_cls = define_class(
        &mut space,
        "Engine.SeqEvent_RemoteEvent",
        Some(seq_event_cls),
        &[("EventName", PropKind::Name)],
    );
    let seq_activated_cls = define_class(
        &mut space,
        "Engine.SeqEvent_SequenceActivated",
        Some(seq_event_cls),
        &[("InputLabel", PropKind::Str)],
    );
    let touch_ev_cls = define_class(&mut space, "Engine.SeqEvent_Touch", Some(seq_event_cls), &[]);
    let used_ev_cls = define_class(&mut space, "Engine.SeqEvent_Used", Some(seq_event_cls), &[]);

    let seq_act_cls = define_class(&mut space, "Engine.SequenceAction", Some(seq_op_cls), &[]);
    let seq_cond_cls = define_class(&mut space, "Engine.SequenceCondition", Some(seq_op_cls), &[]);

    let finish_seq_cls = define_class(
        &mut space,
        "Engine.SeqAct_FinishSequence",
        Some(seq_act_cls),
        &[("OutputLabel", PropKind::Str)],
    );
    let delay_cls = define_class(
        &mut space,
        "Engine.SeqAct_Delay",
        Some(seq_act_cls),
        &[("Duration", PropKind::Float)],
    );
    let gate_cls = define_class(
        &mut space,
        "Engine.SeqAct_Gate",
        Some(seq_act_cls),
        &[
            ("bOpen", PropKind::Bool),
            ("AutoCloseCount", PropKind::Int),
            ("CurrentCloseCount", PropKind::Int),
        ],
    );
    let switch_cls = define_class(
        &mut space,
        "Engine.SeqAct_Switch",
        Some(seq_act_cls),
        &[
            ("LinkCount", PropKind::Int),
            ("IncrementAmount", PropKind::Int),
            ("bLooping", PropKind::Bool),
        ],
    );
    let activate_remote_cls = define_class(
        &mut space,
        "Engine.SeqAct_ActivateRemoteEvent",
        Some(seq_act_cls),
        &[("EventName", PropKind::Name)],
    );
    let set_bool_cls = define_class(
        &mut space,
        "Engine.SeqAct_SetBool",
        Some(seq_act_cls),
        &[("DefaultValue", PropKind::Bool)],
    );
    let set_int_cls = define_class(
        &mut space,
        "Engine.SeqAct_SetInt",
        Some(seq_act_cls),
        &[("DefaultValue", PropKind::Int)],
    );
    let compare_bool_cls = define_class(
        &mut space,
        "Engine.SeqCond_CompareBool",
        Some(seq_cond_cls),
        &[("bResult", PropKind::Bool)],
    );
    let compare_int_cls = define_class(
        &mut space,
        "Engine.SeqCond_CompareInt",
        Some(seq_cond_cls),
        &[("ValueA", PropKind::Int), ("ValueB", PropKind::Int)],
    );
    let camera_fade_cls = define_class(
        &mut space,
        "Engine.SeqAct_CameraFade",
        Some(seq_act_cls),
        &[
            ("FadeOpacity", PropKind::Float),
            ("FadeTime", PropKind::Float),
            ("FadeColor", PropKind::Struct(color_ty)),
            ("bPersistFade", PropKind::Bool),
            ("bFadeAudio", PropKind::Bool),
        ],
    );
    let toggle_hidden_cls = define_class(&mut space, "Engine.SeqAct_ToggleHidden", Some(seq_act_cls), &[]);
    let teleport_cls = define_class(
        &mut space,
        "Engine.SeqAct_Teleport",
        Some(seq_act_cls),
        &[("bUpdateRotation", PropKind::Bool)],
    );
    let log_cls = define_class(&mut space, "Engine.SeqAct_Log", Some(seq_act_cls), &[]);

    // Matinee classes
    let interp_cls = define_class(
        &mut space,
        "Engine.SeqAct_Interp",
        Some(seq_act_cls),
        &[
            ("Position", PropKind::Float),
            ("PlayRate", PropKind::Float),
            ("bIsPlaying", PropKind::Bool),
            ("bPaused", PropKind::Bool),
            ("bReversePlayback", PropKind::Bool),
            ("bLooping", PropKind::Bool),
            ("bRewindOnPlay", PropKind::Bool),
            ("bNoResetOnRewind", PropKind::Bool),
            ("bRewindIfAlreadyPlaying", PropKind::Bool),
            ("bForceStartPos", PropKind::Bool),
            ("ForceStartPosition", PropKind::Float),
            ("bIsSkipped", PropKind::Bool),
            ("bInterpForPathBuilding", PropKind::Bool),
            ("bSkipNextUpdate", PropKind::Bool),
            ("bLastFrameEventFired", PropKind::Bool),
            ("bFireCompleteEventWhenJumpToLastFrame", PropKind::Bool),
            ("bClientSideOnly", PropKind::Bool),
        ],
    );
    let interp_data_cls = define_class(
        &mut space,
        "Engine.InterpData",
        Some(obj_cls),
        &[
            ("InterpLength", PropKind::Float),
            ("InterpGroups", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        ],
    );
    let interp_group_cls = define_class(
        &mut space,
        "Engine.InterpGroup",
        Some(obj_cls),
        &[
            ("GroupName", PropKind::Name),
            ("bIsFolder", PropKind::Bool),
            ("bRunTracksWhenSkippingToLastFrame", PropKind::Bool),
            ("InterpTracks", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        ],
    );
    let event_key_ty = define_struct(
        &mut space,
        "Engine.InterpTrackEvent.EventTrackKey",
        &[("Time", PropKind::Float), ("EventName", PropKind::Name)],
    );
    let interp_track_event_cls = define_class(
        &mut space,
        "Engine.InterpTrackEvent",
        Some(obj_cls),
        &[
            ("bDisableTrack", PropKind::Bool),
            ("bIsRecording", PropKind::Bool),
            ("bFireEventsWhenForwards", PropKind::Bool),
            ("bFireEventsWhenBackwards", PropKind::Bool),
            ("bFireEventsWhenJumpingForwards", PropKind::Bool),
            ("EventTrack", PropKind::Array(Box::new(PropKind::Struct(event_key_ty)))),
        ],
    );

    // Dialog + AkEvent classes
    let ak_event_cls = define_class(
        &mut space,
        "Engine.AkEvent",
        Some(obj_cls),
        &[
            ("ShortId", PropKind::Int),
            ("WwiseName", PropKind::Str),
            ("MinDuration", PropKind::Float),
            ("MaxDuration", PropKind::Float),
        ],
    );
    let dialog_tag_cls = define_class(
        &mut space,
        "WillowGame.WillowDialogEventTag",
        Some(obj_cls),
        &[
            ("bIsEchoEvent", PropKind::Bool),
            ("bDoesNotOverrideSamePriority", PropKind::Bool),
            ("bGroupEvent", PropKind::Bool),
            ("bSoundEffect", PropKind::Bool),
            ("bOncePerSession", PropKind::Bool),
            ("bMultiplayerOnly", PropKind::Bool),
            ("ParentTag", PropKind::Object { class: obj_cls }),
        ],
    );
    let dialog_name_tag_cls = define_class(&mut space, "GearboxFramework.GearboxDialogNameTag", Some(obj_cls), &[]);
    let talk_data_ty = define_struct(
        &mut space,
        "GearboxFramework.GearboxDialogAct_Talk.DialogTalkData",
        &[
            ("NameTag", PropKind::Object { class: dialog_name_tag_cls }),
            ("TalkAkEvent", PropKind::Object { class: ak_event_cls }),
        ],
    );
    let dialog_act_talk_cls = define_class(
        &mut space,
        "GearboxFramework.GearboxDialogAct_Talk",
        Some(obj_cls),
        &[
            ("TalkData", PropKind::Array(Box::new(PropKind::Struct(talk_data_ty)))),
            ("OutputDelay", PropKind::Float),
            ("bInstigatorTalker", PropKind::Bool),
            ("bEnableNoMatch", PropKind::Bool),
        ],
    );
    let dialog_event_ty = define_struct(
        &mut space,
        "GearboxFramework.GearboxDialogGroup.DialogEvent",
        &[
            ("Tag", PropKind::Object { class: dialog_tag_cls }),
            ("bEnabled", PropKind::Bool),
            ("OutputAction", PropKind::Object { class: dialog_act_talk_cls }),
        ],
    );
    let dialog_group_cls = define_class(
        &mut space,
        "GearboxFramework.GearboxDialogGroup",
        Some(obj_cls),
        &[
            ("DialogEvents", PropKind::Array(Box::new(PropKind::Struct(dialog_event_ty)))),
            ("ParentGroup", PropKind::Object { class: obj_cls }),
        ],
    );
    let trigger_dialog_cls = define_class(
        &mut space,
        "GearboxFramework.GearboxSeqAct_TriggerDialogName",
        Some(seq_act_cls),
        &[
            ("Group", PropKind::Object { class: dialog_group_cls }),
            ("EventTag", PropKind::Object { class: dialog_tag_cls }),
            ("NameTag", PropKind::Object { class: dialog_name_tag_cls }),
        ],
    );

    // Gearbox/Willow gameplay ops
    let ai_scripted_cls = define_class(
        &mut space,
        "WillowGame.WillowSeqAct_AIScripted",
        Some(seq_act_cls),
        &[("LookAt", PropKind::Object { class: actor_cls })],
    );
    let pop_spawn_cls = define_class(
        &mut space,
        "WillowGame.WillowSeqAct_PopulationSpawn",
        Some(seq_act_cls),
        &[("PopulationDef", PropKind::Object { class: obj_cls })],
    );
    let mission_update_cls = define_class(
        &mut space,
        "WillowGame.WillowSeqAct_UpdateMission",
        Some(seq_act_cls),
        &[("ObjectiveName", PropKind::Str)],
    );

    // Variables
    let seq_var_cls = define_class(
        &mut space,
        "Engine.SequenceVariable",
        Some(seq_obj_cls),
        &[("VarName", PropKind::Name)],
    );
    let var_bool_cls = define_class(
        &mut space,
        "Engine.SeqVar_Bool",
        Some(seq_var_cls),
        &[("bValue", PropKind::Int)],
    );
    let var_int_cls = define_class(
        &mut space,
        "Engine.SeqVar_Int",
        Some(seq_var_cls),
        &[("IntValue", PropKind::Int)],
    );
    let var_obj_cls = define_class(
        &mut space,
        "Engine.SeqVar_Object",
        Some(seq_var_cls),
        &[("ObjValue", PropKind::Object { class: obj_cls })],
    );
    let var_named_cls = define_class(
        &mut space,
        "Engine.SeqVar_Named",
        Some(seq_var_cls),
        &[("FindVarName", PropKind::Name)],
    );
    let var_ext_cls = define_class(
        &mut space,
        "Engine.SeqVar_External",
        Some(seq_var_cls),
        &[("VariableLabel", PropKind::Str)],
    );

    let defs = DefStore::new(PackageStore::new_empty(), IdentityPolicy::FirstInScanOrder, parity);
    let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), parity);
    let world = World::new(vm, play_balance().unwrap(), &[]).unwrap();

    let types = SyntheticKismetTypes {
        vec_ty,
        rot_ty,
        color_ty,
        in_link_ty,
        out_target_ty,
        out_link_ty,
        var_link_ty,
        event_key_ty,
        dialog_event_ty,
        talk_data_ty,
        actor_cls,
        world_info_cls,
        seq_cls,
        level_loaded_cls,
        remote_ev_cls,
        seq_activated_cls,
        touch_ev_cls,
        used_ev_cls,
        finish_seq_cls,
        delay_cls,
        gate_cls,
        switch_cls,
        activate_remote_cls,
        set_bool_cls,
        set_int_cls,
        compare_bool_cls,
        compare_int_cls,
        camera_fade_cls,
        toggle_hidden_cls,
        teleport_cls,
        log_cls,
        interp_cls,
        interp_data_cls,
        interp_group_cls,
        interp_track_event_cls,
        trigger_dialog_cls,
        dialog_group_cls,
        dialog_tag_cls,
        dialog_name_tag_cls,
        dialog_act_talk_cls,
        ak_event_cls,
        ai_scripted_cls,
        pop_spawn_cls,
        mission_update_cls,
        var_bool_cls,
        var_int_cls,
        var_obj_cls,
        var_named_cls,
        var_ext_cls,
    };
    (world, types)
}

fn alloc_obj(vm: &mut Vm, cls: ClassId, name: &str, outer: Option<ObjRef>) -> ObjRef {
    let o = vm.instantiate(cls, name).unwrap();
    vm.space.heap.get_mut(o).unwrap().outer = outer;
    o
}

fn make_in_link(t: &SyntheticKismetTypes, desc: &str) -> Value {
    Value::structure(
        t.in_link_ty,
        vec![Value::Str(desc.into()), Value::Bool(false), Value::Float(0.0)],
    )
}

fn make_out_link(t: &SyntheticKismetTypes, desc: &str, targets: &[(ObjRef, i32)]) -> Value {
    let links: Vec<Value> = targets
        .iter()
        .map(|&(op, idx)| Value::structure(t.out_target_ty, vec![Value::Object(Some(op)), Value::Int(idx)]))
        .collect();
    Value::structure(
        t.out_link_ty,
        vec![
            Value::Str(desc.into()),
            Value::array(links),
            Value::Bool(false),
            Value::Float(0.0),
        ],
    )
}

fn make_var_link(t: &SyntheticKismetTypes, desc: &str, vars: &[ObjRef]) -> Value {
    let list: Vec<Value> = vars.iter().map(|&v| Value::Object(Some(v))).collect();
    Value::structure(t.var_link_ty, vec![Value::Str(desc.into()), Value::array(list)])
}

fn attach_world_info(world: &mut World, t: &SyntheticKismetTypes) -> ObjRef {
    let wi = alloc_obj(&mut world.vm, t.world_info_cls, "WorldInfo_0", None);
    set_prop(&mut world.vm, wi, "TimeDilation", Value::Float(1.0));
    set_prop(&mut world.vm, wi, "TickGroup", Value::Byte(0));
    set_prop(&mut world.vm, wi, "Physics", Value::Byte(0));
    set_prop(&mut world.vm, wi, "Role", Value::Byte(3));
    set_prop(&mut world.vm, wi, "RemoteRole", Value::Byte(0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();
    wi
}

// ---------------------------------------------------------------------------------------------------------------
// Synthetic Tests
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn synthetic_nested_subsequence_remote_event_delay_gate_switch_and_fade() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);
    let sub_seq = alloc_obj(&mut world.vm, t.seq_cls, "Sub_Sequence", Some(main_seq));

    // Sub-sequence ops: SeqEvent_SequenceActivated("EnterSub") -> SetBool(true) -> CompareBool -> FinishSequence("SubDone")
    let sub_act = alloc_obj(&mut world.vm, t.seq_activated_cls, "SeqActivated_0", Some(sub_seq));
    let sub_set_bool = alloc_obj(&mut world.vm, t.set_bool_cls, "SetBool_0", Some(sub_seq));
    let sub_set_ext = alloc_obj(&mut world.vm, t.set_int_cls, "SetExtInt_0", Some(sub_seq));
    let sub_cmp_bool = alloc_obj(&mut world.vm, t.compare_bool_cls, "CmpBool_0", Some(sub_seq));
    let sub_finish = alloc_obj(&mut world.vm, t.finish_seq_cls, "Finish_0", Some(sub_seq));
    let bool_var = alloc_obj(&mut world.vm, t.var_bool_cls, "Flag_Bool", Some(sub_seq));
    let ext_var = alloc_obj(&mut world.vm, t.var_ext_cls, "ExtVar_0", Some(sub_seq));
    set_prop(&mut world.vm, bool_var, "bValue", Value::Int(0));
    set_prop(&mut world.vm, ext_var, "VariableLabel", Value::Str("ExtInt".into()));

    set_prop(&mut world.vm, sub_act, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, sub_act, "InputLabel", Value::Str("EnterSub".into()));
    set_prop(
        &mut world.vm,
        sub_act,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(sub_set_bool, 0)])]),
    );

    set_prop(&mut world.vm, sub_set_bool, "DefaultValue", Value::Bool(true));
    set_prop(
        &mut world.vm,
        sub_set_bool,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[bool_var])]),
    );
    set_prop(
        &mut world.vm,
        sub_set_bool,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(sub_set_ext, 0)])]),
    );

    set_prop(&mut world.vm, sub_set_ext, "DefaultValue", Value::Int(77));
    set_prop(
        &mut world.vm,
        sub_set_ext,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[ext_var])]),
    );
    set_prop(
        &mut world.vm,
        sub_set_ext,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(sub_cmp_bool, 0)])]),
    );

    set_prop(
        &mut world.vm,
        sub_cmp_bool,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Bool", &[bool_var])]),
    );
    set_prop(
        &mut world.vm,
        sub_cmp_bool,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "True", &[(sub_finish, 0)]),
            make_out_link(&t, "False", &[]),
        ]),
    );
    set_prop(&mut world.vm, sub_finish, "OutputLabel", Value::Str("SubDone".into()));

    set_prop(
        &mut world.vm,
        sub_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(sub_act)),
            Value::Object(Some(sub_set_bool)),
            Value::Object(Some(sub_set_ext)),
            Value::Object(Some(sub_cmp_bool)),
            Value::Object(Some(sub_finish)),
            Value::Object(Some(bool_var)),
            Value::Object(Some(ext_var)),
        ]),
    );

    // Main sequence: LevelLoaded -> Delay(0.1s) -> Gate(closed) -> Switch(LinkCount=2) -> [0]: Sub_Sequence -> SetInt(42) + CameraFade
    // RemoteEvent("UnlockGate") opens the Gate and re-enters it.
    let ev_loaded = alloc_obj(&mut world.vm, t.level_loaded_cls, "LevelLoaded_0", Some(main_seq));
    let delay_op = alloc_obj(&mut world.vm, t.delay_cls, "Delay_0", Some(main_seq));
    let gate_op = alloc_obj(&mut world.vm, t.gate_cls, "Gate_0", Some(main_seq));
    let switch_op = alloc_obj(&mut world.vm, t.switch_cls, "Switch_0", Some(main_seq));
    let ev_remote = alloc_obj(&mut world.vm, t.remote_ev_cls, "RemoteEv_0", Some(main_seq));
    let set_int_op = alloc_obj(&mut world.vm, t.set_int_cls, "SetInt_0", Some(main_seq));
    let fade_op = alloc_obj(&mut world.vm, t.camera_fade_cls, "Fade_0", Some(main_seq));
    let int_var = alloc_obj(&mut world.vm, t.var_int_cls, "Result_Int", Some(main_seq));
    set_prop(&mut world.vm, int_var, "IntValue", Value::Int(0));

    set_prop(&mut world.vm, ev_loaded, "bEnabled", Value::Bool(true));
    set_prop(
        &mut world.vm,
        ev_loaded,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "Loaded and Visible", &[(delay_op, 0)]),
            make_out_link(&t, "Beginning of Level", &[]),
        ]),
    );

    set_prop(&mut world.vm, delay_op, "Duration", Value::Float(0.10));
    set_prop(
        &mut world.vm,
        delay_op,
        "InputLinks",
        Value::array(vec![make_in_link(&t, "Start"), make_in_link(&t, "Stop")]),
    );
    set_prop(
        &mut world.vm,
        delay_op,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Finished", &[(gate_op, 0)])]),
    );

    set_prop(&mut world.vm, gate_op, "bOpen", Value::Bool(false));
    set_prop(&mut world.vm, gate_op, "AutoCloseCount", Value::Int(0));
    set_prop(
        &mut world.vm,
        gate_op,
        "InputLinks",
        Value::array(vec![
            make_in_link(&t, "In"),
            make_in_link(&t, "Open"),
            make_in_link(&t, "Close"),
            make_in_link(&t, "Toggle"),
        ]),
    );
    set_prop(
        &mut world.vm,
        gate_op,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(switch_op, 0)])]),
    );

    set_prop(&mut world.vm, switch_op, "LinkCount", Value::Int(2));
    set_prop(&mut world.vm, switch_op, "IncrementAmount", Value::Int(1));
    set_prop(
        &mut world.vm,
        switch_op,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "Link 1", &[(sub_seq, 0)]),
            make_out_link(&t, "Link 2", &[(fade_op, 0)]),
        ]),
    );

    let ext_target_int = alloc_obj(&mut world.vm, t.var_int_cls, "ExtTarget_Int", Some(main_seq));
    set_prop(&mut world.vm, ext_target_int, "IntValue", Value::Int(0));
    set_prop(
        &mut world.vm,
        sub_seq,
        "InputLinks",
        Value::array(vec![make_in_link(&t, "EnterSub")]),
    );
    set_prop(
        &mut world.vm,
        sub_seq,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "ExtInt", &[ext_target_int])]),
    );
    set_prop(
        &mut world.vm,
        sub_seq,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "SubDone", &[(set_int_op, 0)])]),
    );

    set_prop(&mut world.vm, set_int_op, "DefaultValue", Value::Int(42));
    set_prop(
        &mut world.vm,
        set_int_op,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[int_var])]),
    );
    let cmp_int = alloc_obj(&mut world.vm, t.compare_int_cls, "CmpInt_0", Some(main_seq));
    let act_rem = alloc_obj(&mut world.vm, t.activate_remote_cls, "ActRemote_0", Some(main_seq));
    let ev_done_rem = alloc_obj(&mut world.vm, t.remote_ev_cls, "DoneRemoteEv_0", Some(main_seq));
    let set_done_bool = alloc_obj(&mut world.vm, t.set_bool_cls, "SetDoneBool_0", Some(main_seq));
    let done_bool_var = alloc_obj(&mut world.vm, t.var_bool_cls, "DoneBool_0", Some(main_seq));
    set_prop(&mut world.vm, done_bool_var, "bValue", Value::Int(0));

    set_prop(&mut world.vm, cmp_int, "ValueB", Value::Int(42));
    set_prop(
        &mut world.vm,
        cmp_int,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "A", &[int_var])]),
    );
    set_prop(
        &mut world.vm,
        cmp_int,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "A == B", &[(act_rem, 0)])]),
    );
    let done_remote_name = world.vm.space.names.intern("SubSequenceComplete");
    set_prop(&mut world.vm, act_rem, "EventName", Value::Name(done_remote_name));
    set_prop(&mut world.vm, ev_done_rem, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, ev_done_rem, "EventName", Value::Name(done_remote_name));
    set_prop(
        &mut world.vm,
        ev_done_rem,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(set_done_bool, 0)])]),
    );
    set_prop(&mut world.vm, set_done_bool, "DefaultValue", Value::Bool(true));
    set_prop(
        &mut world.vm,
        set_done_bool,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[done_bool_var])]),
    );
    set_prop(
        &mut world.vm,
        set_int_op,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(cmp_int, 0)])]),
    );

    let fade_color = Value::structure(
        t.color_ty,
        vec![Value::Byte(0), Value::Byte(0), Value::Byte(0), Value::Byte(255)],
    );
    set_prop(&mut world.vm, fade_op, "FadeOpacity", Value::Float(1.0));
    set_prop(&mut world.vm, fade_op, "FadeTime", Value::Float(0.2));
    set_prop(&mut world.vm, fade_op, "FadeColor", fade_color);
    set_prop(&mut world.vm, fade_op, "bPersistFade", Value::Bool(true));

    let unlock_name = world.vm.space.names.intern("UnlockGate");
    set_prop(&mut world.vm, ev_remote, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, ev_remote, "EventName", Value::Name(unlock_name));
    set_prop(
        &mut world.vm,
        ev_remote,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(gate_op, 1), (gate_op, 0)])]),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(ev_loaded)),
            Value::Object(Some(delay_op)),
            Value::Object(Some(gate_op)),
            Value::Object(Some(switch_op)),
            Value::Object(Some(ev_remote)),
            Value::Object(Some(ev_done_rem)),
            Value::Object(Some(set_int_op)),
            Value::Object(Some(cmp_int)),
            Value::Object(Some(act_rem)),
            Value::Object(Some(set_done_bool)),
            Value::Object(Some(fade_op)),
            Value::Object(Some(sub_seq)),
            Value::Object(Some(int_var)),
            Value::Object(Some(ext_target_int)),
            Value::Object(Some(done_bool_var)),
        ]),
    );

    world.record_game_sequences([main_seq]).unwrap();
    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();
    notify_level_sequence_bringup(&mut world.vm, SequenceBringupEvent::BeginPlay).unwrap();

    // Tick 0.15s: LevelLoaded fires -> Delay completes -> Gate is CLOSED so Switch & Sub_Sequence must NOT fire yet.
    for _ in 0..10 {
        world.tick(0.02).unwrap();
    }
    assert_eq!(get_prop(&world.vm, bool_var, "bValue"), Value::Int(0));
    assert_eq!(get_prop(&world.vm, int_var, "IntValue"), Value::Int(0));

    // Fire RemoteEvent("UnlockGate") -> opens Gate & enters it -> Switch[0] -> Sub_Sequence -> SetBool(true) +
    // SetExtInt(77 via SeqVar_External) -> Finish -> SetInt(42) -> CompareInt(42 == 42) -> ActivateRemoteEvent("SubSequenceComplete")!
    let fired = kismet.borrow_mut().fire_remote_event(&mut world.vm, "UnlockGate", None);
    assert_eq!(fired, 1);
    world.tick(0.02).unwrap();
    assert_eq!(get_prop(&world.vm, bool_var, "bValue"), Value::Int(1));
    assert_eq!(get_prop(&world.vm, ext_target_int, "IntValue"), Value::Int(77));
    assert_eq!(get_prop(&world.vm, int_var, "IntValue"), Value::Int(42));
    assert_eq!(get_prop(&world.vm, done_bool_var, "bValue"), Value::Int(1));

    // Second Gate impulse hits Switch[1] -> CameraFade! Step through GameplayWorld to verify GameplayStepReply carries fade!
    kismet.borrow_mut().activate_op(&mut world.vm, gate_op, 0);
    let mut gw = GameplayWorld::new(
        world,
        CollisionWorld::new(Vec::new()),
        NavMap::new(Vec::new()),
        Gun::new(Err(NotYet::not_read("synthetic test gun", "tests"))),
        true,
    )
    .unwrap();
    let mut req = GameplayStepRequest::default();
    req.step = 1;
    req.dt = 0.10;
    req.eye = [0.0, 0.0, 64.0];
    req.fly_active = true;
    let reply1 = gw.step_gameplay(&req);
    assert!(reply1.kismet_camera_fade.is_some(), "SeqAct_CameraFade must populate GameplayStepReply on activation");
    req.step = 2;
    let reply = gw.step_gameplay(&req);
    let fade = reply.kismet_camera_fade.expect("SeqAct_CameraFade must remain active across ticks");
    assert!(
        (fade.alpha - 0.5).abs() < 1e-3,
        "expected interpolated fade alpha ~0.5 after 0.1s of 0.2s fade, got {}",
        fade.alpha
    );
    assert!(reply.kismet_diagnostics.sequences_indexed >= 2);
    assert!(reply.kismet_diagnostics.impulses_executed > 0);
}

#[test]
fn synthetic_matinee_event_track_chains_into_dialog_with_short_id() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);

    // Build cooked AkEvent with exact ShortId + WwiseName + duration.
    let ak_ev = alloc_obj(&mut world.vm, t.ak_event_cls, "Ak_Play_Synthetic_Cue", None);
    set_prop(&mut world.vm, ak_ev, "ShortId", Value::Int(0x1234_5678));
    set_prop(&mut world.vm, ak_ev, "WwiseName", Value::Str("Play_Synthetic_Cue".into()));
    set_prop(&mut world.vm, ak_ev, "MaxDuration", Value::Float(0.20));

    let name_tag = alloc_obj(&mut world.vm, t.dialog_name_tag_cls, "DialogName_SynthSpeaker", None);
    let ev_tag = alloc_obj(&mut world.vm, t.dialog_tag_cls, "DialogTag_SynthIntro", None);
    set_prop(&mut world.vm, ev_tag, "bIsEchoEvent", Value::Bool(true));

    let talk_act = alloc_obj(&mut world.vm, t.dialog_act_talk_cls, "TalkAct_0", None);
    let td = Value::structure(
        t.talk_data_ty,
        vec![Value::Object(Some(name_tag)), Value::Object(Some(ak_ev))],
    );
    set_prop(&mut world.vm, talk_act, "TalkData", Value::array(vec![td]));
    set_prop(&mut world.vm, talk_act, "OutputDelay", Value::Float(0.05));

    let dlg_group = alloc_obj(&mut world.vm, t.dialog_group_cls, "DialogGroup_Synth", None);
    let de = Value::structure(
        t.dialog_event_ty,
        vec![
            Value::Object(Some(ev_tag)),
            Value::Bool(true),
            Value::Object(Some(talk_act)),
        ],
    );
    set_prop(&mut world.vm, dlg_group, "DialogEvents", Value::array(vec![de]));

    // Dialog Kismet op with distinct Out + Finished outputs writing two bool vars.
    let dlg_op = alloc_obj(&mut world.vm, t.trigger_dialog_cls, "TriggerDialog_0", Some(main_seq));
    let out_set = alloc_obj(&mut world.vm, t.set_bool_cls, "SetBool_Out", Some(main_seq));
    let fin_set = alloc_obj(&mut world.vm, t.set_bool_cls, "SetBool_Fin", Some(main_seq));
    let comp_set = alloc_obj(&mut world.vm, t.set_bool_cls, "SetBool_Comp", Some(main_seq));
    let var_out = alloc_obj(&mut world.vm, t.var_bool_cls, "Var_Out", Some(main_seq));
    let var_fin = alloc_obj(&mut world.vm, t.var_bool_cls, "Var_Fin", Some(main_seq));
    let var_comp = alloc_obj(&mut world.vm, t.var_bool_cls, "Var_Comp", Some(main_seq));
    for v in [var_out, var_fin, var_comp] {
        set_prop(&mut world.vm, v, "bValue", Value::Int(0));
    }
    for (op, var) in [(out_set, var_out), (fin_set, var_fin), (comp_set, var_comp)] {
        set_prop(&mut world.vm, op, "DefaultValue", Value::Bool(true));
        set_prop(
            &mut world.vm,
            op,
            "VariableLinks",
            Value::array(vec![make_var_link(&t, "Target", &[var])]),
        );
    }

    set_prop(&mut world.vm, dlg_op, "Group", Value::Object(Some(dlg_group)));
    set_prop(&mut world.vm, dlg_op, "EventTag", Value::Object(Some(ev_tag)));
    set_prop(&mut world.vm, dlg_op, "NameTag", Value::Object(Some(name_tag)));
    set_prop(
        &mut world.vm,
        dlg_op,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "Out", &[(out_set, 0)]),
            make_out_link(&t, "Finished", &[(fin_set, 0)]),
        ]),
    );

    // Matinee SeqAct_Interp with InterpTrackEvent firing "TriggerCue" at t = 0.05s and length 0.15s.
    let cue_name = world.vm.space.names.intern("TriggerCue");
    let ev_track = alloc_obj(&mut world.vm, t.interp_track_event_cls, "EventTrack_0", None);
    set_prop(&mut world.vm, ev_track, "bFireEventsWhenForwards", Value::Bool(true));
    let key = Value::structure(t.event_key_ty, vec![Value::Float(0.05), Value::Name(cue_name)]);
    set_prop(&mut world.vm, ev_track, "EventTrack", Value::array(vec![key]));

    let grp_name = world.vm.space.names.intern("Director");
    let interp_grp = alloc_obj(&mut world.vm, t.interp_group_cls, "InterpGroup_0", None);
    set_prop(&mut world.vm, interp_grp, "GroupName", Value::Name(grp_name));
    set_prop(
        &mut world.vm,
        interp_grp,
        "InterpTracks",
        Value::array(vec![Value::Object(Some(ev_track))]),
    );

    let interp_data = alloc_obj(&mut world.vm, t.interp_data_cls, "InterpData_0", None);
    set_prop(&mut world.vm, interp_data, "InterpLength", Value::Float(0.15));
    set_prop(
        &mut world.vm,
        interp_data,
        "InterpGroups",
        Value::array(vec![Value::Object(Some(interp_grp))]),
    );

    let matinee_op = alloc_obj(&mut world.vm, t.interp_cls, "SeqAct_Interp_0", Some(main_seq));
    set_prop(&mut world.vm, matinee_op, "PlayRate", Value::Float(1.0));
    set_prop(
        &mut world.vm,
        matinee_op,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Data", &[interp_data])]),
    );
    set_prop(
        &mut world.vm,
        matinee_op,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "Completed", &[(comp_set, 0)]),
            make_out_link(&t, "Reversed", &[]),
            make_out_link(&t, "TriggerCue", &[(dlg_op, 0)]),
        ]),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(matinee_op)),
            Value::Object(Some(dlg_op)),
            Value::Object(Some(out_set)),
            Value::Object(Some(fin_set)),
            Value::Object(Some(comp_set)),
            Value::Object(Some(var_out)),
            Value::Object(Some(var_fin)),
            Value::Object(Some(var_comp)),
        ]),
    );

    world.record_game_sequences([main_seq]).unwrap();
    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Activate SeqAct_Interp Play (input 0) directly via KismetRuntime.
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 0);

    // Tick 0.08s: crosses t=0.05s -> InterpTrackEvent("TriggerCue") -> GearboxSeqAct_TriggerDialogName -> Out fires immediately!
    world.tick(0.08).unwrap();
    let out1 = take_frame_outputs(&world.vm);
    assert_eq!(out1.dialogs.len(), 1, "expected 1 emitted dialog command, got {:?}", out1.dialogs);
    assert_eq!(out1.dialogs[0].ak_event_id, Some(0x1234_5678));
    assert_eq!(out1.dialogs[0].event_name, "Play_Synthetic_Cue");
    assert_eq!(out1.dialogs[0].speaker_hint.as_deref(), Some("DialogName_SynthSpeaker"));
    assert!(out1.dialogs[0].is_echo);
    assert_eq!(get_prop(&world.vm, var_out, "bValue"), Value::Int(1), "Out must fire immediately");
    assert_eq!(get_prop(&world.vm, var_fin, "bValue"), Value::Int(0), "Finished must wait for dialog completion");

    // Advance 0.20s -> Matinee finishes (Completed fires back into Kismet!).
    world.tick(0.10).unwrap();
    world.tick(0.10).unwrap();
    assert_eq!(get_prop(&world.vm, var_comp, "bValue"), Value::Int(1), "Matinee Completed must route back into Kismet");

    // Advance past dialog duration (0.20s + 0.05s delay) -> Finished fires!
    world.tick(0.20).unwrap();
    assert_eq!(get_prop(&world.vm, var_fin, "bValue"), Value::Int(1), "Dialog Finished must fire on line completion");
}

#[test]
fn synthetic_impulse_cycle_respects_budget_and_never_hangs() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);
    let log_a = alloc_obj(&mut world.vm, t.log_cls, "Log_A", Some(main_seq));
    let log_b = alloc_obj(&mut world.vm, t.log_cls, "Log_B", Some(main_seq));
    set_prop(
        &mut world.vm,
        log_a,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(log_b, 0)])]),
    );
    set_prop(
        &mut world.vm,
        log_b,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(log_a, 0)])]),
    );
    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![Value::Object(Some(log_a)), Value::Object(Some(log_b))]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    kismet.borrow_mut().activate_op(&mut world.vm, log_a, 0);
    world.tick(0.016).unwrap();

    let out = take_frame_outputs(&world.vm);
    assert_eq!(out.diagnostics.budget_exceeded_ticks, 1);
    assert_eq!(out.diagnostics.impulses_executed, MAX_KISMET_IMPULSES_PER_TICK as u64);
}

#[test]
fn synthetic_touch_used_teleport_toggle_hidden_and_domain_commands() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);
    let trigger_actor = alloc_obj(&mut world.vm, t.actor_cls, "Trigger_0", None);
    let target_actor = alloc_obj(&mut world.vm, t.actor_cls, "Target_0", None);
    let dest_actor = alloc_obj(&mut world.vm, t.actor_cls, "Dest_0", None);
    set_prop(
        &mut world.vm,
        target_actor,
        "Location",
        Value::structure(t.vec_ty, vec![Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)]),
    );
    set_prop(
        &mut world.vm,
        target_actor,
        "Rotation",
        Value::structure(t.rot_ty, vec![Value::Int(0), Value::Int(0), Value::Int(0)]),
    );
    set_prop(&mut world.vm, target_actor, "bHidden", Value::Bool(false));
    set_prop(
        &mut world.vm,
        dest_actor,
        "Location",
        Value::structure(t.vec_ty, vec![Value::Float(500.0), Value::Float(-200.0), Value::Float(100.0)]),
    );
    set_prop(
        &mut world.vm,
        dest_actor,
        "Rotation",
        Value::structure(t.rot_ty, vec![Value::Int(0), Value::Int(16384), Value::Int(0)]),
    );

    let var_target = alloc_obj(&mut world.vm, t.var_obj_cls, "Var_Target", Some(main_seq));
    let var_dest = alloc_obj(&mut world.vm, t.var_obj_cls, "Var_Dest", Some(main_seq));
    let named_target_name = world.vm.space.names.intern("SharedActor");
    set_prop(&mut world.vm, var_target, "VarName", Value::Name(named_target_name));
    set_prop(&mut world.vm, var_target, "ObjValue", Value::Object(Some(target_actor)));
    set_prop(&mut world.vm, var_dest, "ObjValue", Value::Object(Some(dest_actor)));

    let var_named = alloc_obj(&mut world.vm, t.var_named_cls, "Named_Target", Some(main_seq));
    set_prop(&mut world.vm, var_named, "FindVarName", Value::Name(named_target_name));

    let ev_touch = alloc_obj(&mut world.vm, t.touch_ev_cls, "Touch_0", Some(main_seq));
    let ev_used = alloc_obj(&mut world.vm, t.used_ev_cls, "Used_0", Some(main_seq));
    let teleport = alloc_obj(&mut world.vm, t.teleport_cls, "Teleport_0", Some(main_seq));
    let toggle_hidden = alloc_obj(&mut world.vm, t.toggle_hidden_cls, "Hide_0", Some(main_seq));
    let ai_op = alloc_obj(&mut world.vm, t.ai_scripted_cls, "AIScripted_0", Some(main_seq));
    let pop_op = alloc_obj(&mut world.vm, t.pop_spawn_cls, "PopSpawn_0", Some(main_seq));
    let mis_op = alloc_obj(&mut world.vm, t.mission_update_cls, "MissionUpd_0", Some(main_seq));

    set_prop(&mut world.vm, ev_touch, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, ev_touch, "Originator", Value::Object(Some(trigger_actor)));
    set_prop(
        &mut world.vm,
        ev_touch,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Touched", &[(teleport, 0)])]),
    );

    set_prop(&mut world.vm, teleport, "bUpdateRotation", Value::Bool(true));
    set_prop(
        &mut world.vm,
        teleport,
        "VariableLinks",
        Value::array(vec![
            make_var_link(&t, "Target", &[var_named]),
            make_var_link(&t, "Destination", &[var_dest]),
        ]),
    );
    set_prop(
        &mut world.vm,
        teleport,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(toggle_hidden, 0)])]),
    );

    set_prop(
        &mut world.vm,
        toggle_hidden,
        "InputLinks",
        Value::array(vec![make_in_link(&t, "Hide"), make_in_link(&t, "UnHide")]),
    );
    set_prop(
        &mut world.vm,
        toggle_hidden,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[var_named])]),
    );

    set_prop(&mut world.vm, ev_used, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, ev_used, "Originator", Value::Object(Some(trigger_actor)));
    set_prop(
        &mut world.vm,
        ev_used,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Used", &[(ai_op, 0)])]),
    );

    set_prop(
        &mut world.vm,
        ai_op,
        "VariableLinks",
        Value::array(vec![
            make_var_link(&t, "Target", &[var_named]),
            make_var_link(&t, "Destination", &[var_dest]),
        ]),
    );
    set_prop(
        &mut world.vm,
        ai_op,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(pop_op, 0)])]),
    );

    set_prop(
        &mut world.vm,
        pop_op,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[var_dest])]),
    );
    set_prop(
        &mut world.vm,
        pop_op,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(mis_op, 0)])]),
    );
    set_prop(&mut world.vm, mis_op, "ObjectiveName", Value::Str("SyntheticObj".into()));

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(ev_touch)),
            Value::Object(Some(ev_used)),
            Value::Object(Some(teleport)),
            Value::Object(Some(toggle_hidden)),
            Value::Object(Some(ai_op)),
            Value::Object(Some(pop_op)),
            Value::Object(Some(mis_op)),
            Value::Object(Some(var_target)),
            Value::Object(Some(var_dest)),
            Value::Object(Some(var_named)),
        ]),
    );

    world.record_game_sequences([main_seq]).unwrap();
    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();
    kismet.borrow_mut().index_world_sequences(&mut world.vm, &[main_seq]);

    assert_eq!(kismet.borrow_mut().fire_touch_event(&mut world.vm, trigger_actor, None), 1);
    assert_eq!(kismet.borrow_mut().fire_used_event(&mut world.vm, trigger_actor, None), 1);
    world.tick(0.016).unwrap();

    assert_eq!(get_prop(&world.vm, target_actor, "bHidden"), Value::Bool(true));
    let loc = get_prop(&world.vm, target_actor, "Location");
    let s = loc.as_struct().unwrap();
    assert_eq!(s.fields[0], Value::Float(500.0));
    assert_eq!(s.fields[1], Value::Float(-200.0));
    assert_eq!(s.fields[2], Value::Float(100.0));

    let out = take_frame_outputs(&world.vm);
    assert_eq!(out.ai_cmds.len(), 1);
    assert_eq!(out.population_cmds.len(), 1);
    assert_eq!(out.mission_cmds.len(), 1);
    assert_eq!(out.mission_cmds[0].objective_name.as_deref(), Some("SyntheticObj"));
}

#[test]
fn synthetic_reference_mode_refuses_kismet_runtime_invariantly() {
    let (mut world, _t) = build_synthetic_world(ParityMode::Reference);
    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));

    let err = install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(_)),
        "ParityMode::Reference must refuse install_kismet_runtime with NotYet, got {err:?}"
    );
    let tick_err = kismet.borrow_mut().tick(&mut world.vm, 0.016).unwrap_err();
    assert!(
        matches!(tick_err, VmError::NotYet(_)),
        "ParityMode::Reference must refuse KismetRuntime::tick with NotYet, got {tick_err:?}"
    );
    assert!(kismet_runtime_of(&world.vm).is_none());
}

#[test]
fn synthetic_delay_zero_cycle_remote_event_cycle_and_deferred_matinee_callback() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);

    // 1. SeqAct_Delay(0.0) self-cycle must hit budget exactly once per tick without hanging.
    let delay_cycle = alloc_obj(&mut world.vm, t.delay_cls, "DelayZeroCycle", Some(main_seq));
    set_prop(&mut world.vm, delay_cycle, "Duration", Value::Float(0.0));
    set_prop(
        &mut world.vm,
        delay_cycle,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Finished", &[(delay_cycle, 0)])]),
    );

    // 2. Circular ActivateRemoteEvent <-> RemoteEvent cycle.
    let loop_name = world.vm.space.names.intern("LoopEv");
    let ev_loop = alloc_obj(&mut world.vm, t.remote_ev_cls, "Ev_Loop", Some(main_seq));
    let act_loop = alloc_obj(&mut world.vm, t.activate_remote_cls, "Act_Loop", Some(main_seq));
    set_prop(&mut world.vm, ev_loop, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, ev_loop, "EventName", Value::Name(loop_name));
    set_prop(&mut world.vm, act_loop, "EventName", Value::Name(loop_name));
    set_prop(
        &mut world.vm,
        ev_loop,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(act_loop, 0)])]),
    );

    // 3. Matinee op whose InterpTrackEvent fires on a budget-exhausted tick must be deferred to the next tick (never dropped!).
    let deferred_var = alloc_obj(&mut world.vm, t.var_bool_cls, "DeferredCb_Bool", Some(main_seq));
    set_prop(&mut world.vm, deferred_var, "bValue", Value::Int(0));
    let set_deferred = alloc_obj(&mut world.vm, t.set_bool_cls, "SetDeferred", Some(main_seq));
    set_prop(&mut world.vm, set_deferred, "DefaultValue", Value::Bool(true));
    set_prop(
        &mut world.vm,
        set_deferred,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[deferred_var])]),
    );

    let cue_name = world.vm.space.names.intern("DeferredCue");
    let ev_track = alloc_obj(&mut world.vm, t.interp_track_event_cls, "EvTrack_Def", None);
    set_prop(&mut world.vm, ev_track, "bFireEventsWhenForwards", Value::Bool(true));
    let key = Value::structure(t.event_key_ty, vec![Value::Float(0.05), Value::Name(cue_name)]);
    set_prop(&mut world.vm, ev_track, "EventTrack", Value::array(vec![key]));
    let grp_name = world.vm.space.names.intern("DirDef");
    let interp_grp = alloc_obj(&mut world.vm, t.interp_group_cls, "Grp_Def", None);
    set_prop(&mut world.vm, interp_grp, "GroupName", Value::Name(grp_name));
    set_prop(
        &mut world.vm,
        interp_grp,
        "InterpTracks",
        Value::array(vec![Value::Object(Some(ev_track))]),
    );
    let interp_data = alloc_obj(&mut world.vm, t.interp_data_cls, "Data_Def", None);
    set_prop(&mut world.vm, interp_data, "InterpLength", Value::Float(0.20));
    set_prop(
        &mut world.vm,
        interp_data,
        "InterpGroups",
        Value::array(vec![Value::Object(Some(interp_grp))]),
    );
    let matinee_op = alloc_obj(&mut world.vm, t.interp_cls, "Interp_Def", Some(main_seq));
    set_prop(&mut world.vm, matinee_op, "PlayRate", Value::Float(1.0));
    set_prop(
        &mut world.vm,
        matinee_op,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Data", &[interp_data])]),
    );
    set_prop(
        &mut world.vm,
        matinee_op,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "Completed", &[]),
            make_out_link(&t, "Reversed", &[]),
            make_out_link(&t, "DeferredCue", &[(set_deferred, 0)]),
        ]),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(delay_cycle)),
            Value::Object(Some(ev_loop)),
            Value::Object(Some(act_loop)),
            Value::Object(Some(matinee_op)),
            Value::Object(Some(set_deferred)),
            Value::Object(Some(deferred_var)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Start Matinee first (at t=0.01s, before key at 0.05s).
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 0);
    world.tick(0.01).unwrap();
    assert_eq!(get_prop(&world.vm, deferred_var, "bValue"), Value::Int(0));

    // On this tick: trigger Delay(0) cycle (exhausts budget) WHILE Matinee crosses t=0.05s!
    kismet.borrow_mut().activate_op(&mut world.vm, delay_cycle, 0);
    world.tick(0.06).unwrap();
    let d1 = kismet.borrow().diagnostics().clone();
    assert_eq!(d1.budget_exceeded_ticks, 1, "budget_exceeded_ticks must increment at most once per tick");
    assert_eq!(get_prop(&world.vm, deferred_var, "bValue"), Value::Int(0), "deferred callback runs on next tick");

    // Next tick drains the deferred Matinee callback cleanly!
    world.tick(0.01).unwrap();
    assert_eq!(get_prop(&world.vm, deferred_var, "bValue"), Value::Int(1), "deferred Matinee callback must NOT be dropped");

    // Trigger circular RemoteEvent cycle -> hits budget once more cleanly.
    kismet.borrow_mut().fire_remote_event(&mut world.vm, "LoopEv", None);
    world.tick(0.01).unwrap();
    let d2 = kismet.borrow().diagnostics().clone();
    assert_eq!(d2.budget_exceeded_ticks, 2);
}

#[test]
fn synthetic_matinee_reverse_stop_pause_via_kismet() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);
    let rev_var = alloc_obj(&mut world.vm, t.var_bool_cls, "Reversed_Bool", Some(main_seq));
    let comp_var = alloc_obj(&mut world.vm, t.var_bool_cls, "Completed_Bool", Some(main_seq));
    set_prop(&mut world.vm, rev_var, "bValue", Value::Int(0));
    set_prop(&mut world.vm, comp_var, "bValue", Value::Int(0));

    let set_rev = alloc_obj(&mut world.vm, t.set_bool_cls, "SetRev", Some(main_seq));
    let set_comp = alloc_obj(&mut world.vm, t.set_bool_cls, "SetComp", Some(main_seq));
    for (op, var) in [(set_rev, rev_var), (set_comp, comp_var)] {
        set_prop(&mut world.vm, op, "DefaultValue", Value::Bool(true));
        set_prop(
            &mut world.vm,
            op,
            "VariableLinks",
            Value::array(vec![make_var_link(&t, "Target", &[var])]),
        );
    }

    let interp_data = alloc_obj(&mut world.vm, t.interp_data_cls, "Data_RSP", None);
    set_prop(&mut world.vm, interp_data, "InterpLength", Value::Float(1.0));
    let matinee_op = alloc_obj(&mut world.vm, t.interp_cls, "Interp_RSP", Some(main_seq));
    set_prop(&mut world.vm, matinee_op, "PlayRate", Value::Float(1.0));
    set_prop(
        &mut world.vm,
        matinee_op,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Data", &[interp_data])]),
    );
    set_prop(
        &mut world.vm,
        matinee_op,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "Completed", &[(set_comp, 0)]),
            make_out_link(&t, "Reversed", &[(set_rev, 0)]),
        ]),
    );
    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(matinee_op)),
            Value::Object(Some(set_rev)),
            Value::Object(Some(set_comp)),
            Value::Object(Some(rev_var)),
            Value::Object(Some(comp_var)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(Rc::clone(&matinee), None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Play (input 0) for 0.30s -> position ~0.30.
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 0);
    world.tick(0.30).unwrap();
    let pos_before_pause = matinee.borrow().op_state(matinee_op).unwrap().position;
    assert!((pos_before_pause - 0.30).abs() < 1e-3, "pos={pos_before_pause}");

    // Pause (input 3) -> position must freeze while paused!
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 3);
    world.tick(0.25).unwrap();
    let pos_after_pause = matinee.borrow().op_state(matinee_op).unwrap().position;
    assert!((pos_after_pause - pos_before_pause).abs() < 1e-3, "paused pos drifted: {pos_after_pause}");

    // Reverse (input 1) -> plays backward to 0.0 and fires Reversed!
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 1);
    world.tick(0.40).unwrap();
    world.tick(0.05).unwrap();
    assert_eq!(get_prop(&world.vm, rev_var, "bValue"), Value::Int(1), "Reversed must fire at 0.0");
    assert_eq!(get_prop(&world.vm, comp_var, "bValue"), Value::Int(0));

    // Play again to 0.40s, then Stop (input 2) mid-track -> neither Completed nor Reversed fires!
    set_prop(&mut world.vm, rev_var, "bValue", Value::Int(0));
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 0);
    world.tick(0.40).unwrap();
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 2);
    world.tick(0.10).unwrap();
    world.tick(0.10).unwrap();
    assert!(!matinee.borrow().op_state(matinee_op).unwrap().active);
    assert_eq!(get_prop(&world.vm, comp_var, "bValue"), Value::Int(0), "Stop mid-track must not fire Completed");
    assert_eq!(get_prop(&world.vm, rev_var, "bValue"), Value::Int(0), "Stop mid-track must not fire Reversed");
}

#[test]
fn synthetic_dialog_group_cycle_guard_and_once_per_session_arbitration() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);

    // 1. Cyclic ParentGroup (group_a <-> group_b) with no matching tag -> must terminate cleanly with 0 dialogs.
    let group_a = alloc_obj(&mut world.vm, t.dialog_group_cls, "CyclicGroup_A", None);
    let group_b = alloc_obj(&mut world.vm, t.dialog_group_cls, "CyclicGroup_B", None);
    set_prop(&mut world.vm, group_a, "ParentGroup", Value::Object(Some(group_b)));
    set_prop(&mut world.vm, group_b, "ParentGroup", Value::Object(Some(group_a)));

    let missing_tag = alloc_obj(&mut world.vm, t.dialog_tag_cls, "Tag_Missing", None);
    let cyc_op = alloc_obj(&mut world.vm, t.trigger_dialog_cls, "TriggerCyclic", Some(main_seq));
    set_prop(&mut world.vm, cyc_op, "Group", Value::Object(Some(group_a)));
    set_prop(&mut world.vm, cyc_op, "EventTag", Value::Object(Some(missing_tag)));

    // 2. bOncePerSession dialog inside a genuine synthetic package (so `DialogSystem::trigger_group_event` runs
    //    directly instead of falling back to the runtime-object walker!):
    //    - Cooked `MaxDuration = 0.25s` is honored by `set_timed_line_player` (Finished fires after 0.30s, well
    //      before `DEFAULT_KISMET_DIALOG_DURATION_SEC = 1.5s`).
    //    - Second trigger is suppressed by `DialogSystem`'s `bOncePerSession` arbitration and MUST NOT fall through
    //      to `walk_dialog_group_for_command`.
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    let mut st = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "StrProperty",
        "NameProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let s_obj = st.class("Object", 0);
    let s_ev_data = toy_struct(&mut st, s_obj, "DialogEventData", None);
    st.prop("Object", s_ev_data, "Tag", 0, s_obj);
    st.prop("Bool", s_ev_data, "bEnabled", 0, 0);
    st.prop("Object", s_ev_data, "OutputAction", 0, s_obj);
    let s_talk_entry = toy_struct(&mut st, s_obj, "TalkEntry", None);
    st.prop("Object", s_talk_entry, "NameTag", 0, s_obj);
    st.prop("Object", s_talk_entry, "TalkAkEvent", 0, s_obj);
    let s_out_link = toy_struct(&mut st, s_obj, "OutLink", None);
    toy_array_of(&mut st, s_out_link, "Links", "Object", s_obj);
    let s_tag_cls = st.class("GearboxDialogEventTag", s_obj);
    st.prop("Object", s_tag_cls, "Priority", 0, s_obj);
    st.prop("Object", s_tag_cls, "ParentTag", 0, s_tag_cls);
    for b in [
        "bIsEchoEvent",
        "bDoesNotOverrideSamePriority",
        "bGroupEvent",
        "bSoundEffect",
        "bOncePerSession",
        "bMultiplayerOnly",
    ] {
        st.prop("Bool", s_tag_cls, b, 0, 0);
    }
    let s_group_cls = st.class("GearboxDialogGroup", s_obj);
    toy_array_of(&mut st, s_group_cls, "DialogEvents", "Struct", s_ev_data);
    st.prop("Object", s_group_cls, "ParentGroup", 0, s_group_cls);
    let s_act_cls = st.class("GearboxDialogAct", s_obj);
    toy_array_of(&mut st, s_act_cls, "OutputLinks", "Struct", s_out_link);
    let s_talk_cls = st.class("GearboxDialogAct_Talk", s_act_cls);
    st.prop("Bool", s_talk_cls, "bEnableNoMatch", 0, 0);
    st.prop("Object", s_talk_cls, "TalkerVariable", 0, s_obj);
    st.prop("Float", s_talk_cls, "OutputDelay", 0, 0);
    st.prop("Bool", s_talk_cls, "bInstigatorTalker", 0, 0);
    toy_array_of(&mut st, s_talk_cls, "TalkData", "Struct", s_talk_entry);
    let s_ak_cls = st.class("AkEvent", s_obj);
    st.prop("Int", s_ak_cls, "ShortId", 0, 0);
    st.prop("Str", s_ak_cls, "WwiseName", 0, 0);
    st.prop("Float", s_ak_cls, "MaxDuration", 0, 0);

    let add_exp = |st: &mut ScriptToy, cls: i32, name: &str, tags: &[Vec<u8>]| -> i32 {
        let mut payload = ints(&[0]);
        for tag in tags {
            payload.extend_from_slice(tag);
        }
        payload.extend_from_slice(&st.none);
        st.p.add_export_with(Export::new(cls, name, payload))
    };
    let elem = |st: &ScriptToy, tags: &[Vec<u8>]| -> Vec<u8> {
        let mut body = Vec::new();
        for tag in tags {
            body.extend_from_slice(tag);
        }
        body.extend_from_slice(&st.none);
        body
    };

    let s_name_id = add_exp(&mut st, s_obj, "Name_Once", &[]);
    let s_ak_tags = vec![
        st.p.int_tag("ShortId", 0x00AA_BBCC),
        st.p.str_tag("WwiseName", "Play_Once_Line"),
        st.p.float_tag("MaxDuration", 0.25),
    ];
    let s_ak_id = add_exp(&mut st, s_ak_cls, "Ak_OnceLine", &s_ak_tags);
    let s_tag_tags = vec![
        st.p.bool_tag("bIsEchoEvent", true),
        st.p.bool_tag("bOncePerSession", true),
    ];
    let s_tag_id = add_exp(&mut st, s_tag_cls, "Tag_Once", &s_tag_tags);
    let td_tags = vec![
        st.p.object_tag("NameTag", s_name_id),
        st.p.object_tag("TalkAkEvent", s_ak_id),
    ];
    let td_body = elem(&st, &td_tags);
    let td_arr = st.p.array_tag("TalkData", 1, &td_body);
    let s_talk_id = add_exp(&mut st, s_talk_cls, "Talk_Once", &[td_arr]);
    let de_tags = vec![
        st.p.object_tag("Tag", s_tag_id),
        st.p.bool_tag("bEnabled", true),
        st.p.object_tag("OutputAction", s_talk_id),
    ];
    let de_body = elem(&st, &de_tags);
    let de_arr = st.p.array_tag("DialogEvents", 1, &de_body);
    let s_group_id = add_exp(&mut st, s_group_cls, "Group_Once", &[de_arr]);
    let pkg_bytes = st.build();

    let tmp_dir = std::env::temp_dir().join(format!(
        "ow-kismet-dialog-arb-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let defs = DefStore::from_synthetic(
        &tmp_dir,
        &[("SynthDialogArb.upk", &pkg_bytes)],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut pkg_vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let pkg_id = {
        let (code, store) = pkg_vm.defs.code_mut();
        code.package(store, "SynthDialogArb").unwrap()
    };
    let group_once = pkg_vm
        .defs
        .resolve_ref(&mut pkg_vm.space, pkg_id, s_group_id)
        .unwrap()
        .unwrap();
    let tag_once = pkg_vm
        .defs
        .resolve_ref(&mut pkg_vm.space, pkg_id, s_tag_id)
        .unwrap()
        .unwrap();
    let name_once = pkg_vm
        .defs
        .resolve_ref(&mut pkg_vm.space, pkg_id, s_name_id)
        .unwrap()
        .unwrap();

    // Minimal Kismet classes on `pkg_vm` for the trigger op + Finished flag.
    let obj_cls2 = pkg_vm.space.classes.by_path("SynthDialogArb.Object").unwrap();
    let out_target_ty2 = define_struct(
        &mut pkg_vm.space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls2 }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_ty2 = define_struct(
        &mut pkg_vm.space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty2)))),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let var_link_ty2 = define_struct(
        &mut pkg_vm.space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("LinkedVariables", PropKind::Array(Box::new(PropKind::Object { class: obj_cls2 }))),
        ],
    );
    let seq_op_cls2 = define_class(
        &mut pkg_vm.space,
        "Engine.SequenceOp",
        Some(obj_cls2),
        &[
            ("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty2)))),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty2)))),
        ],
    );
    let seq_cls2 = define_class(
        &mut pkg_vm.space,
        "Engine.Sequence",
        Some(seq_op_cls2),
        &[("SequenceObjects", PropKind::Array(Box::new(PropKind::Object { class: obj_cls2 })))],
    );
    let var_bool_cls2 = define_class(
        &mut pkg_vm.space,
        "Engine.SeqVar_Bool",
        Some(obj_cls2),
        &[("bValue", PropKind::Int)],
    );
    let set_bool_cls2 = define_class(
        &mut pkg_vm.space,
        "Engine.SeqAct_SetBool",
        Some(seq_op_cls2),
        &[("DefaultValue", PropKind::Bool)],
    );
    let trig_cls2 = define_class(
        &mut pkg_vm.space,
        "GearboxFramework.GearboxSeqAct_TriggerDialog",
        Some(seq_op_cls2),
        &[
            ("Group", PropKind::Object { class: obj_cls2 }),
            ("EventTag", PropKind::Object { class: obj_cls2 }),
            ("NameTag", PropKind::Object { class: obj_cls2 }),
        ],
    );
    let main_seq2 = alloc_obj(&mut pkg_vm, seq_cls2, "Main_Sequence", None);
    let fin_var = alloc_obj(&mut pkg_vm, var_bool_cls2, "FinFlag", Some(main_seq2));
    set_prop(&mut pkg_vm, fin_var, "bValue", Value::Int(0));
    let set_fin = alloc_obj(&mut pkg_vm, set_bool_cls2, "SetFin", Some(main_seq2));
    set_prop(&mut pkg_vm, set_fin, "DefaultValue", Value::Bool(true));
    let var_link_val = Value::structure(
        var_link_ty2,
        vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(fin_var))])],
    );
    set_prop(&mut pkg_vm, set_fin, "VariableLinks", Value::array(vec![var_link_val]));

    let once_op = alloc_obj(&mut pkg_vm, trig_cls2, "TriggerOnce", Some(main_seq2));
    set_prop(&mut pkg_vm, once_op, "Group", Value::Object(Some(group_once)));
    set_prop(&mut pkg_vm, once_op, "EventTag", Value::Object(Some(tag_once)));
    set_prop(&mut pkg_vm, once_op, "NameTag", Value::Object(Some(name_once)));
    let out_link_empty = Value::structure(
        out_link_ty2,
        vec![Value::Str("Out".into()), Value::array(vec![]), Value::Bool(false), Value::Float(0.0)],
    );
    let fin_target = Value::structure(
        out_target_ty2,
        vec![Value::Object(Some(set_fin)), Value::Int(0)],
    );
    let out_link_fin = Value::structure(
        out_link_ty2,
        vec![
            Value::Str("Finished".into()),
            Value::array(vec![fin_target]),
            Value::Bool(false),
            Value::Float(0.0),
        ],
    );
    set_prop(
        &mut pkg_vm,
        once_op,
        "OutputLinks",
        Value::array(vec![out_link_empty, out_link_fin]),
    );
    set_prop(
        &mut pkg_vm,
        main_seq2,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(once_op)),
            Value::Object(Some(set_fin)),
            Value::Object(Some(fin_var)),
        ]),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![Value::Object(Some(cyc_op))]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Cyclic group terminates cleanly with 0 dialogs.
    kismet.borrow_mut().activate_op(&mut world.vm, cyc_op, 0);
    world.tick(0.016).unwrap();
    assert!(take_frame_outputs(&world.vm).dialogs.is_empty());

    // Now test DialogSystem arbitration + MaxDuration=0.25s + bOncePerSession suppression on `pkg_vm`.
    let matinee2 = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet2 = Rc::new(RefCell::new(KismetRuntime::new(matinee2, Some(pkg_id))));
    kismet2.borrow_mut().index_world_sequences(&mut pkg_vm, &[main_seq2]);

    // First bOncePerSession trigger emits 1 line with exact ShortId via DialogSystem.
    kismet2.borrow_mut().activate_op(&mut pkg_vm, once_op, 0);
    kismet2.borrow_mut().tick(&mut pkg_vm, 0.05).unwrap();
    let out1 = kismet2.borrow_mut().take_frame_outputs();
    assert_eq!(out1.dialogs.len(), 1);
    assert_eq!(out1.dialogs[0].ak_event_id, Some(0x00AA_BBCC));
    assert_eq!(out1.dialogs[0].event_name, "Ak_OnceLine");
    assert_eq!(
        get_prop(&pkg_vm, fin_var, "bValue"),
        Value::Int(0),
        "line is still active at t=0.05s (< MaxDuration 0.25s)"
    );

    // Advance past MaxDuration (0.25s) — well below DEFAULT_KISMET_DIALOG_DURATION_SEC (1.5s) — Finished fires!
    kismet2.borrow_mut().tick(&mut pkg_vm, 0.25).unwrap();
    let _ = kismet2.borrow_mut().take_frame_outputs();
    assert_eq!(
        get_prop(&pkg_vm, fin_var, "bValue"),
        Value::Int(1),
        "set_timed_line_player must honor AkEventInfo.duration_sec (0.25s) and fire Finished"
    );

    // Re-trigger -> suppressed by DialogSystem bOncePerSession arbitration (must NOT fall back to walker!).
    kismet2.borrow_mut().activate_op(&mut pkg_vm, once_op, 0);
    kismet2.borrow_mut().tick(&mut pkg_vm, 0.05).unwrap();
    let out2 = kismet2.borrow_mut().take_frame_outputs();
    assert!(
        out2.dialogs.is_empty(),
        "bOncePerSession suppression must NOT fall back to dialog group walker, got {:?}",
        out2.dialogs
    );
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn synthetic_non_finite_dt_fade_time_and_level_unloaded_guard() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);

    // 1. SeqEvent_LevelLoaded whose OutputLinks[0] is "Level Unloaded" MUST NOT fire on level load!
    let unloaded_var = alloc_obj(&mut world.vm, t.var_bool_cls, "UnloadedFired", Some(main_seq));
    set_prop(&mut world.vm, unloaded_var, "bValue", Value::Int(0));
    let set_unloaded = alloc_obj(&mut world.vm, t.set_bool_cls, "SetUnloaded", Some(main_seq));
    set_prop(&mut world.vm, set_unloaded, "DefaultValue", Value::Bool(true));
    set_prop(
        &mut world.vm,
        set_unloaded,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[unloaded_var])]),
    );
    let ev_loaded = alloc_obj(&mut world.vm, t.level_loaded_cls, "LevelLoaded_UnloadedOnly", Some(main_seq));
    set_prop(&mut world.vm, ev_loaded, "bEnabled", Value::Bool(true));
    set_prop(
        &mut world.vm,
        ev_loaded,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Level Unloaded", &[(set_unloaded, 0)])]),
    );

    // 2. SeqAct_CameraFade with FadeTime = f32::INFINITY and f32::MAX must clamp cleanly (never INFINITY).
    let fade_inf = alloc_obj(&mut world.vm, t.camera_fade_cls, "FadeInf", Some(main_seq));
    set_prop(&mut world.vm, fade_inf, "FadeOpacity", Value::Float(1.0));
    set_prop(&mut world.vm, fade_inf, "FadeTime", Value::Float(f32::INFINITY));
    set_prop(&mut world.vm, fade_inf, "bPersistFade", Value::Bool(true));

    let fade_max = alloc_obj(&mut world.vm, t.camera_fade_cls, "FadeMax", Some(main_seq));
    set_prop(&mut world.vm, fade_max, "FadeOpacity", Value::Float(1.0));
    set_prop(&mut world.vm, fade_max, "FadeTime", Value::Float(f32::MAX));
    set_prop(&mut world.vm, fade_max, "bPersistFade", Value::Bool(true));

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(ev_loaded)),
            Value::Object(Some(set_unloaded)),
            Value::Object(Some(unloaded_var)),
            Value::Object(Some(fade_inf)),
            Value::Object(Some(fade_max)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Non-finite and negative dt must be rejected cleanly without mutating clock.
    assert!(matches!(kismet.borrow_mut().tick(&mut world.vm, f32::NAN), Err(VmError::Script { .. })));
    assert!(matches!(kismet.borrow_mut().tick(&mut world.vm, f32::INFINITY), Err(VmError::Script { .. })));
    assert!(matches!(kismet.borrow_mut().tick(&mut world.vm, -0.05), Err(VmError::Script { .. })));
    assert_eq!(kismet.borrow().now(), 0.0);

    // fire_level_loaded must NOT fire "Level Unloaded" at index 0.
    kismet.borrow_mut().index_world_sequences(&mut world.vm, &[main_seq]);
    assert_eq!(kismet.borrow_mut().fire_level_loaded(&mut world.vm, true, true), 0);
    world.tick(0.016).unwrap();
    assert_eq!(get_prop(&world.vm, unloaded_var, "bValue"), Value::Int(0));

    // FadeTime = INFINITY clamps to 0.0 (instant fade) and stays finite.
    kismet.borrow_mut().activate_op(&mut world.vm, fade_inf, 0);
    world.tick(0.016).unwrap();
    let f1 = kismet.borrow().active_camera_fade().cloned().unwrap();
    assert!(f1.duration_sec.is_finite() && f1.alpha.is_finite() && f1.duration_sec == 0.0);

    // FadeTime = f32::MAX clamps to MAX_KISMET_TIMER_SEC (never INFINITY).
    kismet.borrow_mut().activate_op(&mut world.vm, fade_max, 0);
    world.tick(0.016).unwrap();
    let f2 = kismet.borrow().active_camera_fade().cloned().unwrap();
    assert!(f2.duration_sec.is_finite() && f2.duration_sec <= MAX_KISMET_TIMER_SEC as f32);
}

#[test]
fn synthetic_diag_keys_overflow_and_reference_mode_guards() {
    // 1. KismetRuntimeDiagnostics caps distinct keys at MAX_KISMET_DIAG_KEYS and rolls excess into KISMET_DIAG_OVERFLOW_KEY.
    let mut diag = KismetRuntimeDiagnostics::default();
    for i in 0..(MAX_KISMET_DIAG_KEYS + 15) {
        diag.record_op(&format!("Synth.Op_{i}"));
    }
    assert_eq!(diag.op_class_counts.len(), MAX_KISMET_DIAG_KEYS);
    assert_eq!(
        diag.op_class_counts.get(KISMET_DIAG_OVERFLOW_KEY).copied(),
        Some(16),
        "excess keys past MAX_KISMET_DIAG_KEYS-1 must roll into overflow bucket"
    );

    // 2. ParityMode::Reference: read_ak_event_info returns None, and register_host_off_packs binds neither
    //    SkeletalMeshComponent.Blink nor WillowLeviathanService.IsLeviathanEnabled; even if invoked in Reference,
    //    they refuse with NotYet.
    let (mut ref_world, t) = build_synthetic_world(ParityMode::Reference);
    let ak_ev = alloc_obj(&mut ref_world.vm, t.ak_event_cls, "Ak_Ref", None);
    set_prop(&mut ref_world.vm, ak_ev, "ShortId", Value::Int(0x7777));
    assert!(
        read_ak_event_info(&mut ref_world.vm, &Value::Object(Some(ak_ev))).is_none(),
        "read_ak_event_info must return None in ParityMode::Reference"
    );
    register_host_off_packs(&mut ref_world.vm).unwrap();
    assert!(!ref_world.vm.is_bound_in("Engine", "SkeletalMeshComponent.Blink(float,float)"));
    assert!(!ref_world.vm.is_bound_in("WillowGame", "WillowLeviathanService.IsLeviathanEnabled()"));

    // Register in Off, then switch parity to Reference to verify the native closures themselves refuse Reference!
    let (mut off_world, _) = build_synthetic_world(ParityMode::Off);
    let obj_cls = off_world.vm.space.classes.by_path("Core.Object").unwrap();
    let skel_cls = define_class(&mut off_world.vm.space, "Engine.SkeletalMeshComponent", Some(obj_cls), &[]);
    let lev_cls = define_class(&mut off_world.vm.space, "WillowGame.WillowLeviathanService", Some(obj_cls), &[]);
    let p_dur = PropertyDecl::new(off_world.vm.space.names.intern("Duration"), PropKind::Float);
    let p_close = PropertyDecl::new(off_world.vm.space.names.intern("CloseTime"), PropKind::Float);
    let f_blink = off_world
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("Engine.SkeletalMeshComponent.Blink").unwrap(),
                "SkeletalMeshComponent.Blink(float,float)",
            )
            .with_owner(skel_cls)
            .with_params(vec![p_dur, p_close]),
        )
        .unwrap();
    let f_lev = off_world
        .vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowLeviathanService.IsLeviathanEnabled").unwrap(),
                "WillowLeviathanService.IsLeviathanEnabled()",
            )
            .with_owner(lev_cls),
        )
        .unwrap();
    register_host_off_packs(&mut off_world.vm).unwrap();
    let skel = alloc_obj(&mut off_world.vm, skel_cls, "Skel_0", None);
    let lev = alloc_obj(&mut off_world.vm, lev_cls, "Lev_0", None);

    // Succeeds in Off:
    assert_eq!(off_world.vm.call(f_blink, Some(skel), vec![Value::Float(0.1), Value::Float(0.2)]).unwrap().ret, Value::None);
    assert_eq!(off_world.vm.call(f_lev, Some(lev), vec![]).unwrap().ret, Value::Bool(false));

    // Refuses with NotYet in Reference:
    off_world.vm.parity = ParityMode::Reference;
    off_world.vm.rng = ow_core::rand::GameRng::from_world_seed(1, ParityMode::Reference);
    assert!(matches!(
        off_world.vm.call(f_blink, Some(skel), vec![Value::Float(0.1), Value::Float(0.2)]),
        Err(VmError::NotYet(_))
    ));
    assert!(matches!(
        off_world.vm.call(f_lev, Some(lev), vec![]),
        Err(VmError::NotYet(_))
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// Real-Install E2E Proof (`#[ignore]`): Glacial_P, SouthernShelf_P, Sanctuary_P
// ---------------------------------------------------------------------------------------------------------------

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_P.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

#[test]
#[ignore = "reads real installed BL2 maps (Glacial_P, SouthernShelf_P, Sanctuary_P) and Wwise/Subtitle catalogs"]
fn real_install_generic_kismet_glacial_shelf_sanctuary_e2e() {
    let handle = std::thread::Builder::new()
        .name("kismet-e2e".into())
        .stack_size(ow_vm::interp::STACK_SIZE)
        .spawn(run_real_install_generic_kismet_e2e)
        .expect("spawn deep-stack thread for real-install Kismet E2E");
    handle.join().unwrap();
}

fn run_real_install_generic_kismet_e2e() {
    let cooked = discover_cooked_dir().expect(
        "BL2 install not found; set OW_BL2_ROOT / OW_GAME_DIR or install under Steam default path",
    );
    let vo_catalog = WwiseVoCatalog::discover(&cooked, Some("English(US)"));
    let subtitles = SubtitleCatalog::load_from_game(&cooked);
    println!(
        "=== REAL INSTALL CATALOGS: vo_archives={} banks={} streams={} subtitles={} ===",
        vo_catalog.archive_count(),
        vo_catalog.bank_count(),
        vo_catalog.stream_count(),
        subtitles.len()
    );

    let mut failures = Vec::new();
    let dt = 1.0 / 60.0;

    for map in ["Glacial_P", "SouthernShelf_P", "Sanctuary_P"] {
        let (mut world, summary) = match build_installed(cooked.clone(), map.to_string(), ParityMode::Off) {
            Ok(pair) => pair,
            Err(e) => {
                failures.push(format!("{map}: build_installed failed: {e}"));
                continue;
            }
        };

        let kismet_rc = match kismet_runtime_of(&world.vm) {
            Some(rt) => rt,
            None => {
                failures.push(format!("{map}: KismetRuntime was not installed on VM"));
                continue;
            }
        };

        // Run 180 frames (3.0 seconds) of automatic LevelLoaded + LevelStartup Kismet/Matinee/Dialog execution.
        let mut all_dialogs = Vec::new();
        let mut total_ai_cmds = 0usize;
        let mut total_pop_cmds = 0usize;
        let mut total_mis_cmds = 0usize;
        let mut total_door_cmds = 0usize;
        let mut matinee_ak_events = 0usize;
        let mut matinee_director_frames = 0usize;
        let mut halted_err: Option<String> = None;

        for frame_i in 0..180 {
            if let Err(e) = world.tick(dt) {
                halted_err = Some(format!("tick {}: {e}", frame_i + 1));
                break;
            }
            let out = take_frame_outputs(&world.vm);
            all_dialogs.extend(out.dialogs);
            total_ai_cmds += out.ai_cmds.len();
            total_pop_cmds += out.population_cmds.len();
            total_mis_cmds += out.mission_cmds.len();
            total_door_cmds += out.door_cmds.len();
            matinee_ak_events += out.matinee_presentation.ak_events.len();
            if out.matinee_presentation.director_camera.is_some() {
                matinee_director_frames += 1;
            }
        }

        // On Glacial_P, also locate any nested intro sub-sequence (e.g. ClaptrapIntro) discovered from the cooked
        // package and trigger its entry / dialog / Matinee chain generically, then run 180 more frames (3.0s).
        let mut intro_seqs_found = 0usize;
        if map == "Glacial_P" && halted_err.is_none() {
            let intro_seqs = kismet_rc.borrow().find_subsequences_by_name("ClaptrapIntro");
            intro_seqs_found = intro_seqs.len();
            for seq in &intro_seqs {
                kismet_rc.borrow_mut().activate_subsequence(&mut world.vm, *seq, "");
            }
            // Also exercise any cooked SeqAct_Interp / GearboxSeqAct_TriggerDialog* inside the intro sub-sequence
            // whose upstream event is an external mission/trigger event not yet fired at LevelLoaded.
            let intro_ops: Vec<(ObjRef, String)> = {
                let kr = kismet_rc.borrow();
                kr.indexed_ops()
                    .iter()
                    .filter_map(|&op| {
                        let outer = world.vm.space.heap.get(op).ok().and_then(|o| o.outer);
                        if outer.is_some_and(|o| intro_seqs.contains(&o)) {
                            let cls = ow_attr::eval::class_path(&world.vm.space, op);
                            if cls.contains("TriggerDialog") || cls.ends_with(".SeqAct_Interp") {
                                return Some((op, cls));
                            }
                        }
                        None
                    })
                    .collect()
            };
            for (op, _) in &intro_ops {
                kismet_rc.borrow_mut().activate_op(&mut world.vm, *op, 0);
            }
            for frame_i in 0..180 {
                if let Err(e) = world.tick(dt) {
                    halted_err = Some(format!("intro tick {}: {e}", frame_i + 1));
                    break;
                }
                let out = take_frame_outputs(&world.vm);
                all_dialogs.extend(out.dialogs);
                total_ai_cmds += out.ai_cmds.len();
                total_pop_cmds += out.population_cmds.len();
                total_mis_cmds += out.mission_cmds.len();
                total_door_cmds += out.door_cmds.len();
                matinee_ak_events += out.matinee_presentation.ak_events.len();
                if out.matinee_presentation.director_camera.is_some() {
                    matinee_director_frames += 1;
                }
            }
        }

        let diag = kismet_rc.borrow().diagnostics().clone();

        // Verify emitted dialogs against real WwiseVoCatalog + SubtitleCatalog!
        let mut wwise_short_id_hits = 0usize;
        let mut wwise_name_hits = 0usize;
        let mut subtitle_hits = 0usize;
        for d in &all_dialogs {
            if let Some(sid) = d.ak_event_id
                && !vo_catalog.resolve_event_by_id(sid).is_empty()
            {
                wwise_short_id_hits += 1;
            }
            if !d.event_name.is_empty() && !vo_catalog.resolve_event_sources(&d.event_name).is_empty() {
                wwise_name_hits += 1;
            }
            if !d.event_name.is_empty() && subtitles.lookup(&d.event_name).is_some() {
                subtitle_hits += 1;
            }
        }

        let seq_names = kismet_rc.borrow().indexed_sequence_names();
        println!("================================================================");
        println!(
            "=== {map} KISMET E2E CENSUS (load={}ms, actors={}, root_seqs={}, sub_seq_names={:?}) ===",
            summary.load_time.as_millis(),
            summary.actors,
            summary.game_sequences,
            seq_names
        );
        println!(
            "halted={:?} intro_seqs_found={} dialogs={} (short_ids={} wwise_id_hits={} wwise_name_hits={} subtitle_hits={}) \
             matinee_ak={} director_frames={} ai_cmds={} pop_cmds={} mis_cmds={} door_cmds={}",
            halted_err,
            intro_seqs_found,
            all_dialogs.len(),
            all_dialogs.iter().filter(|d| d.ak_event_id.is_some()).count(),
            wwise_short_id_hits,
            wwise_name_hits,
            subtitle_hits,
            matinee_ak_events,
            matinee_director_frames,
            total_ai_cmds,
            total_pop_cmds,
            total_mis_cmds,
            total_door_cmds,
        );
        for d in all_dialogs.iter().take(15) {
            println!(
                "  dialog: event='{}' short_id={:?} speaker={:?} echo={} delay={}s",
                d.event_name,
                d.ak_event_id,
                d.speaker_hint,
                d.is_echo,
                ow_core::fmt::fmt_f(f64::from(d.output_delay_sec), 2)
            );
        }
        println!("{}", diag.summary_text());

        if let Some(err) = halted_err {
            failures.push(format!("{map}: world halted during Kismet E2E ticks: {err}"));
        }
        if diag.sequences_indexed == 0 || diag.ops_indexed == 0 {
            failures.push(format!(
                "{map}: expected indexed sequences/ops > 0, got seqs={} ops={}",
                diag.sequences_indexed, diag.ops_indexed
            ));
        }
        if map == "Glacial_P" {
            if intro_seqs_found == 0 {
                failures.push("Glacial_P: expected nested ClaptrapIntro sub-sequence to be indexed".into());
            }
            if diag.matinee_activations == 0 || diag.matinee_event_callbacks == 0 {
                failures.push(format!(
                    "Glacial_P: expected Matinee activations & callbacks > 0, got act={} cb={}",
                    diag.matinee_activations, diag.matinee_event_callbacks
                ));
            }
            if all_dialogs.is_empty() || wwise_short_id_hits == 0 || subtitle_hits == 0 {
                failures.push(format!(
                    "Glacial_P: expected >= 1 Wwise ShortId & Subtitle hit, got dialogs={} wwise_id_hits={} subtitle_hits={}",
                    all_dialogs.len(),
                    wwise_short_id_hits,
                    subtitle_hits
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "real-install generic Kismet E2E failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn synthetic_opening_unblock_stream_in_textures_is_pie_training_fade_and_world_hooks() {
    let (mut world, t) = build_synthetic_world(ParityMode::Off);
    attach_world_info(&mut world, &t);

    let seq_act_cls = world.vm.space.classes.by_path("Engine.SequenceAction").unwrap();
    let seq_cond_cls = world.vm.space.classes.by_path("Engine.SequenceCondition").unwrap();
    let vec2_ty = define_struct(
        &mut world.vm.space,
        "Core.Object.Vector2D",
        &[("X", PropKind::Float), ("Y", PropKind::Float)],
    );
    let stream_tex_cls = define_class(
        &mut world.vm.space,
        "Engine.SeqAct_StreamInTextures",
        Some(seq_act_cls),
        &[],
    );
    let is_pie_cls = define_class(&mut world.vm.space, "Engine.SeqCond_IsPIE", Some(seq_cond_cls), &[]);
    let training_cls = define_class(
        &mut world.vm.space,
        "Engine.SeqAct_DisplayTrainingMessage",
        Some(seq_act_cls),
        &[
            ("MessageTitle", PropKind::Str),
            ("Message", PropKind::Str),
            ("Duration", PropKind::Float),
        ],
    );
    let toggle_cls = define_class(&mut world.vm.space, "Engine.SeqAct_Toggle", Some(seq_act_cls), &[]);
    let dyn_bv_cls = define_class(
        &mut world.vm.space,
        "Engine.DynamicBlockingVolume",
        Some(t.actor_cls),
        &[
            ("bEnabled", PropKind::Bool),
            ("bCollideActors", PropKind::Bool),
            ("bBlockActors", PropKind::Bool),
        ],
    );
    let fade2d_cls = define_class(
        &mut world.vm.space,
        "WillowGame.WillowSeqAct_CameraFade",
        Some(t.camera_fade_cls),
        &[("FadeAlpha", PropKind::Struct(vec2_ty))],
    );

    let main_seq = alloc_obj(&mut world.vm, t.seq_cls, "Main_Sequence", None);

    // Chain: StreamInTextures -> SeqCond_IsPIE (No -> DisplayTrainingMessage -> CameraFade(FadeAlpha 1.0->0.0, 5.0s))
    //        and SeqCond_IsPIE (Yes -> SetPieYes, must NOT fire!)
    let pie_yes_flag = alloc_obj(&mut world.vm, t.var_bool_cls, "PieYesFlag", Some(main_seq));
    set_prop(&mut world.vm, pie_yes_flag, "bValue", Value::Int(0));
    let set_pie_yes = alloc_obj(&mut world.vm, t.set_bool_cls, "SetPieYes", Some(main_seq));
    set_prop(&mut world.vm, set_pie_yes, "DefaultValue", Value::Bool(true));
    set_prop(
        &mut world.vm,
        set_pie_yes,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[pie_yes_flag])]),
    );

    let fade_op = alloc_obj(&mut world.vm, fade2d_cls, "SeqAct_CameraFade_2", Some(main_seq));
    set_prop(
        &mut world.vm,
        fade_op,
        "FadeAlpha",
        Value::structure(vec2_ty, vec![Value::Float(1.0), Value::Float(0.0)]),
    );
    set_prop(&mut world.vm, fade_op, "FadeTime", Value::Float(5.0));
    set_prop(&mut world.vm, fade_op, "bPersistFade", Value::Bool(false));
    // Leave FadeColor at black default (0,0,0,0) to verify inheriting seeded white color on 1.0 -> 0.0 fade-out!
    set_prop(
        &mut world.vm,
        fade_op,
        "FadeColor",
        Value::structure(
            t.color_ty,
            vec![Value::Byte(0), Value::Byte(0), Value::Byte(0), Value::Byte(0)],
        ),
    );

    let training_op = alloc_obj(
        &mut world.vm,
        training_cls,
        "SeqAct_DisplayTrainingMessage_0",
        Some(main_seq),
    );
    set_prop(&mut world.vm, training_op, "MessageTitle", Value::Str("LOOK".into()));
    set_prop(&mut world.vm, training_op, "Message", Value::Str("Move mouse to look around".into()));
    set_prop(&mut world.vm, training_op, "Duration", Value::Float(4.0));
    set_prop(
        &mut world.vm,
        training_op,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(fade_op, 0)])]),
    );

    let is_pie_op = alloc_obj(&mut world.vm, is_pie_cls, "SeqCond_IsPIE_0", Some(main_seq));
    set_prop(
        &mut world.vm,
        is_pie_op,
        "OutputLinks",
        Value::array(vec![
            make_out_link(&t, "Yes", &[(set_pie_yes, 0)]),
            make_out_link(&t, "No", &[(training_op, 0)]),
        ]),
    );

    let stream_op = alloc_obj(
        &mut world.vm,
        stream_tex_cls,
        "SeqAct_StreamInTextures_0",
        Some(main_seq),
    );
    set_prop(
        &mut world.vm,
        stream_op,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Out", &[(is_pie_op, 0)])]),
    );

    // Touch / Used -> SeqAct_Toggle (Turn Off) on DynamicBlockingVolume_Gate
    let trigger_actor = alloc_obj(&mut world.vm, t.actor_cls, "GateTrigger_0", None);
    let gate_actor = alloc_obj(&mut world.vm, dyn_bv_cls, "DynamicBlockingVolume_Gate", None);
    set_prop(&mut world.vm, gate_actor, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, gate_actor, "bCollideActors", Value::Bool(true));
    set_prop(&mut world.vm, gate_actor, "bBlockActors", Value::Bool(true));
    let gate_var = alloc_obj(&mut world.vm, t.var_obj_cls, "GateVar", Some(main_seq));
    set_prop(&mut world.vm, gate_var, "ObjValue", Value::Object(Some(gate_actor)));

    let toggle_gate = alloc_obj(&mut world.vm, toggle_cls, "ToggleGate", Some(main_seq));
    set_prop(
        &mut world.vm,
        toggle_gate,
        "InputLinks",
        Value::array(vec![
            Value::structure(
                t.in_link_ty,
                vec![Value::Str("Turn On".into()), Value::Bool(false), Value::Float(0.0)],
            ),
            Value::structure(
                t.in_link_ty,
                vec![Value::Str("Turn Off".into()), Value::Bool(false), Value::Float(0.0)],
            ),
        ]),
    );
    set_prop(
        &mut world.vm,
        toggle_gate,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[gate_var])]),
    );

    let touch_ev = alloc_obj(&mut world.vm, t.touch_ev_cls, "SeqEvent_Touch_0", Some(main_seq));
    set_prop(&mut world.vm, touch_ev, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, touch_ev, "MaxTriggerCount", Value::Int(0));
    set_prop(&mut world.vm, touch_ev, "Originator", Value::Object(Some(trigger_actor)));
    set_prop(
        &mut world.vm,
        touch_ev,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Touched", &[(toggle_gate, 1)])]),
    );

    let used_flag = alloc_obj(&mut world.vm, t.var_bool_cls, "UsedFlag", Some(main_seq));
    set_prop(&mut world.vm, used_flag, "bValue", Value::Int(0));
    let set_used = alloc_obj(&mut world.vm, t.set_bool_cls, "SetUsed", Some(main_seq));
    set_prop(&mut world.vm, set_used, "DefaultValue", Value::Bool(true));
    set_prop(
        &mut world.vm,
        set_used,
        "VariableLinks",
        Value::array(vec![make_var_link(&t, "Target", &[used_flag])]),
    );
    let used_ev = alloc_obj(&mut world.vm, t.used_ev_cls, "SeqEvent_Used_0", Some(main_seq));
    set_prop(&mut world.vm, used_ev, "bEnabled", Value::Bool(true));
    set_prop(&mut world.vm, used_ev, "MaxTriggerCount", Value::Int(0));
    set_prop(&mut world.vm, used_ev, "Originator", Value::Object(Some(trigger_actor)));
    set_prop(
        &mut world.vm,
        used_ev,
        "OutputLinks",
        Value::array(vec![make_out_link(&t, "Used", &[(set_used, 0)])]),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(stream_op)),
            Value::Object(Some(is_pie_op)),
            Value::Object(Some(set_pie_yes)),
            Value::Object(Some(pie_yes_flag)),
            Value::Object(Some(training_op)),
            Value::Object(Some(fade_op)),
            Value::Object(Some(touch_ev)),
            Value::Object(Some(toggle_gate)),
            Value::Object(Some(gate_var)),
            Value::Object(Some(used_ev)),
            Value::Object(Some(set_used)),
            Value::Object(Some(used_flag)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();
    kismet.borrow_mut().index_world_sequences(&mut world.vm, &[main_seq]);

    // Seed white 1.0 fade (new-game entry from CharacterSelect FadeToWhite).
    kismet.borrow_mut().seed_white_camera_fade(1.0);
    kismet.borrow_mut().activate_op(&mut world.vm, stream_op, 0);
    world.tick(0.016).unwrap();

    let out = take_frame_outputs(&world.vm);
    assert_eq!(get_prop(&world.vm, pie_yes_flag, "bValue"), Value::Int(0), "SeqCond_IsPIE must take No branch");
    assert_eq!(out.training_messages.len(), 1);
    assert_eq!(out.training_messages[0].title.as_deref(), Some("LOOK"));
    assert_eq!(out.training_messages[0].duration_sec, Some(4.0));
    assert_eq!(out.camera_fade_cmds.len(), 1);
    let fade_cmd = &out.camera_fade_cmds[0].state;
    assert!((fade_cmd.from_alpha - 1.0).abs() < 1e-5);
    assert!((fade_cmd.to_alpha - 0.0).abs() < 1e-5);
    assert!((fade_cmd.duration_sec - 5.0).abs() < 1e-5);
    assert_eq!(fade_cmd.color, [1.0, 1.0, 1.0], "must preserve seeded white fade color");

    // Advance 2.5s -> alpha ~ 0.5, then another 2.6s -> finished and cleared (bPersistFade=false).
    world.tick(2.5).unwrap();
    let mid = kismet.borrow().active_camera_fade().cloned().expect("fade mid-flight");
    assert!((mid.alpha - 0.5).abs() < 0.05, "expected ~0.5 alpha at t=2.5s, got {}", mid.alpha);
    world.tick(2.6).unwrap();
    assert!(kismet.borrow().active_camera_fade().is_none(), "fade clears after 5.0s when bPersistFade=false");

    // Test world.rs Touch / Used helpers + DynamicBlockingVolume toggle propagation!
    let mut level_col = ow_assets::movement::level::LevelCollision::from_world(
        CollisionWorld::new(vec![
            ow_assets::movement::collide::Brush::from_hull(
                &[
                    [-10.0, -50.0, 0.0],
                    [10.0, -50.0, 0.0],
                    [-10.0, 50.0, 0.0],
                    [10.0, 50.0, 0.0],
                    [-10.0, -50.0, 100.0],
                    [10.0, -50.0, 100.0],
                    [-10.0, 50.0, 100.0],
                    [10.0, 50.0, 100.0],
                ],
                &[],
                77,
            )
            .unwrap(),
        ]),
        ow_core::DetMap::new(),
    );
    level_col
        .dynamic_blocking_volume_sources
        .insert("DynamicBlockingVolume_Gate".into(), 77);
    assert!(level_col.world.is_source_enabled(77));

    assert_eq!(ow_host::world::fire_touch_event(&mut world.vm, trigger_actor, None), 1);
    assert_eq!(ow_host::world::fire_used_event(&mut world.vm, trigger_actor, None), 1);
    world.tick(0.016).unwrap();
    let out2 = take_frame_outputs(&world.vm);
    assert_eq!(get_prop(&world.vm, used_flag, "bValue"), Value::Int(1));
    assert_eq!(out2.collision_toggles.len(), 1);
    assert!(!out2.collision_toggles[0].enabled);
    assert_eq!(
        ow_host::world::apply_kismet_collision_toggles(&mut level_col, &out2.collision_toggles),
        1
    );
    assert!(!level_col.is_source_enabled(77), "DynamicBlockingVolume_Gate must be disabled by Kismet toggle");
    assert!(ow_host::world::toggle_dynamic_blocking_volume(&mut level_col, "DynamicBlockingVolume_Gate", true));
    assert!(level_col.is_source_enabled(77));
}

#[test]
fn synthetic_camera_fade_explicit_zero_fade_alpha_snaps_to_clear_and_cancels_prior_fade() {
    // Minimal ObjectSpace where `Engine.SeqAct_CameraFade` declares ONLY `FadeAlpha` (no `FadeOpacity`/`ToAlpha`)
    // so B2 (explicit `FadeAlpha = (0.0, 0.0)` snapping to `0.0` instead of defaulting to `1.0`) is tested directly.
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
    let vec2_ty = define_struct(
        &mut space,
        "Core.Object.Vector2D",
        &[("X", PropKind::Float), ("Y", PropKind::Float)],
    );
    let color_ty = define_struct(
        &mut space,
        "Core.Object.Color",
        &[
            ("R", PropKind::Byte { enum_: None }),
            ("G", PropKind::Byte { enum_: None }),
            ("B", PropKind::Byte { enum_: None }),
            ("A", PropKind::Byte { enum_: None }),
        ],
    );
    let physics_enum = space
        .classes
        .define_enum(
            "Engine.Actor.EPhysics",
            ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating", "PHYS_Interpolating"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();
    let actor_cls = define_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("bDeleteMe", PropKind::Bool),
            ("TickGroup", PropKind::Byte { enum_: None }),
            ("Physics", PropKind::Byte { enum_: Some(physics_enum) }),
            ("Role", PropKind::Byte { enum_: None }),
            ("RemoteRole", PropKind::Byte { enum_: None }),
            ("LifeSpan", PropKind::Float),
        ],
    );
    let wi_cls = define_class(
        &mut space,
        "Engine.WorldInfo",
        Some(actor_cls),
        &[
            ("TimeDilation", PropKind::Float),
            ("TimeSeconds", PropKind::Float),
            ("RealTimeSeconds", PropKind::Float),
            ("DeltaSeconds", PropKind::Float),
        ],
    );
    let seq_obj_cls = define_class(&mut space, "Engine.SequenceObject", Some(obj_cls), &[]);
    let out_target_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[("LinkedOp", PropKind::Object { class: obj_cls }), ("InputLinkIdx", PropKind::Int)],
    );
    let out_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty)))),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let seq_op_cls = define_class(
        &mut space,
        "Engine.SequenceOp",
        Some(seq_obj_cls),
        &[("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty))))],
    );
    let seq_cls = define_class(
        &mut space,
        "Engine.Sequence",
        Some(seq_op_cls),
        &[("SequenceObjects", PropKind::Array(Box::new(PropKind::Object { class: seq_obj_cls })))],
    );
    let seq_act_cls = define_class(&mut space, "Engine.SequenceAction", Some(seq_op_cls), &[]);
    let fade_only_alpha_cls = define_class(
        &mut space,
        "Engine.SeqAct_CameraFade",
        Some(seq_act_cls),
        &[
            ("FadeAlpha", PropKind::Struct(vec2_ty)),
            ("FadeTime", PropKind::Float),
            ("bPersistFade", PropKind::Bool),
            ("FadeColor", PropKind::Struct(color_ty)),
        ],
    );

    let defs = DefStore::new(
        PackageStore::new_empty(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    );
    let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
    let wi = alloc_obj(&mut world.vm, wi_cls, "WorldInfo_0", None);
    set_prop(&mut world.vm, wi, "TimeDilation", Value::Float(1.0));
    set_prop(&mut world.vm, wi, "TickGroup", Value::Byte(0));
    set_prop(&mut world.vm, wi, "Physics", Value::Byte(0));
    set_prop(&mut world.vm, wi, "Role", Value::Byte(3));
    set_prop(&mut world.vm, wi, "RemoteRole", Value::Byte(0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    let main_seq = alloc_obj(&mut world.vm, seq_cls, "Main_Sequence", None);

    let slow_fade_in = alloc_obj(&mut world.vm, fade_only_alpha_cls, "SlowFadeIn", Some(main_seq));
    set_prop(
        &mut world.vm,
        slow_fade_in,
        "FadeAlpha",
        Value::structure(vec2_ty, vec![Value::Float(0.0), Value::Float(1.0)]),
    );
    set_prop(&mut world.vm, slow_fade_in, "FadeTime", Value::Float(10.0));
    set_prop(&mut world.vm, slow_fade_in, "bPersistFade", Value::Bool(true));
    set_prop(
        &mut world.vm,
        slow_fade_in,
        "FadeColor",
        Value::structure(
            color_ty,
            vec![Value::Byte(255), Value::Byte(255), Value::Byte(255), Value::Byte(255)],
        ),
    );

    let snap_clear = alloc_obj(&mut world.vm, fade_only_alpha_cls, "SnapClear", Some(main_seq));
    set_prop(
        &mut world.vm,
        snap_clear,
        "FadeAlpha",
        Value::structure(vec2_ty, vec![Value::Float(0.0), Value::Float(0.0)]),
    );
    set_prop(&mut world.vm, snap_clear, "FadeTime", Value::Float(0.0));
    set_prop(&mut world.vm, snap_clear, "bPersistFade", Value::Bool(true));
    set_prop(
        &mut world.vm,
        snap_clear,
        "FadeColor",
        Value::structure(
            color_ty,
            vec![Value::Byte(0), Value::Byte(0), Value::Byte(0), Value::Byte(255)],
        ),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(slow_fade_in)),
            Value::Object(Some(snap_clear)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();
    kismet.borrow_mut().index_world_sequences(&mut world.vm, &[main_seq]);

    // 1. Start slow 10s fade-in and tick 2.0s -> alpha ~ 0.2.
    kismet.borrow_mut().activate_op(&mut world.vm, slow_fade_in, 0);
    world.tick(0.016).unwrap();
    world.tick(2.0).unwrap();
    let mid = kismet.borrow().active_camera_fade().cloned().expect("slow fade active");
    assert!(mid.alpha > 0.15, "expected slow fade mid-flight, got {}", mid.alpha);

    // 2. Fire explicit FadeAlpha=(0.0, 0.0) snap-to-clear: MUST set alpha=0.0 (NOT default 1.0!)
    //    and MUST cancel the earlier SlowFadeIn latent op!
    kismet.borrow_mut().activate_op(&mut world.vm, snap_clear, 0);
    world.tick(0.016).unwrap();
    let cleared = kismet.borrow().active_camera_fade().cloned().expect("held clear fade");
    assert_eq!(cleared.from_alpha, 0.0);
    assert_eq!(cleared.to_alpha, 0.0);
    assert_eq!(cleared.alpha, 0.0, "explicit FadeAlpha=(0.0, 0.0) must snap to 0.0, not default to 1.0");

    // 3. Advance 2.0s more: cancelled SlowFadeIn must NOT overwrite cleared alpha!
    world.tick(2.0).unwrap();
    let after = kismet.borrow().active_camera_fade().cloned().expect("still held clear");
    assert_eq!(after.alpha, 0.0, "prior in-flight CameraFade must be cancelled by newer fade");
}

#[test]
#[ignore = "reads real installed Glacial_P / Glacial_Dynamic.upk to prove ClaptrapIntro flows past SeqAct_StreamInTextures_0"]
fn real_install_glacial_claptrap_intro_unblocked_without_manual_op_kick() {
    let handle = std::thread::Builder::new()
        .name("kismet-glacial-intro-e2e".into())
        .stack_size(ow_vm::interp::STACK_SIZE)
        .spawn(run_real_install_glacial_claptrap_intro_unblocked)
        .expect("spawn deep-stack thread for real-install ClaptrapIntro test");
    handle.join().unwrap();
}

fn run_real_install_glacial_claptrap_intro_unblocked() {
    let cooked = discover_cooked_dir().expect("BL2 install not found");
    let (mut world, _summary) =
        build_installed(cooked.clone(), "Glacial_P".to_string(), ParityMode::Off).expect("build Glacial_P");
    let kismet_rc = kismet_runtime_of(&world.vm).expect("KismetRuntime installed");

    // Seed white 1.0 fade as new-game entry from CharacterSelect FadeToWhite.
    kismet_rc.borrow_mut().seed_white_camera_fade(1.0);

    // Run 30 frames of natural LevelLoaded/LevelStartup first.
    let dt = 1.0 / 60.0;
    let mut all_dialogs = Vec::new();
    let mut all_fade_cmds = Vec::new();
    let mut all_training_cmds = Vec::new();
    for _ in 0..30 {
        world.tick(dt).expect("startup tick");
        let out = take_frame_outputs(&world.vm);
        all_dialogs.extend(out.dialogs);
        all_fade_cmds.extend(out.camera_fade_cmds);
        all_training_cmds.extend(out.training_messages);
    }

    // Activate ONLY the ClaptrapIntro sub-sequence entry (NO manual op kicking of TriggerDialog_1 /
    // SeqAct_CameraFade_2 / SeqAct_Interp_1!).
    let intro_seqs = kismet_rc.borrow().find_subsequences_by_name("ClaptrapIntro");
    assert!(!intro_seqs.is_empty(), "Glacial_P must index ClaptrapIntro sub-sequence");
    for seq in &intro_seqs {
        kismet_rc.borrow_mut().activate_subsequence(&mut world.vm, *seq, "");
    }

    // Advance 660 frames (11.0s) so cooked `TriggerDialog_1.InputLinks[0].ActivateDelay = 9.0s` fires naturally!
    for _ in 0..660 {
        world.tick(dt).expect("intro tick");
        let out = take_frame_outputs(&world.vm);
        all_dialogs.extend(out.dialogs);
        all_fade_cmds.extend(out.camera_fade_cmds);
        all_training_cmds.extend(out.training_messages);
    }

    let diag = kismet_rc.borrow().diagnostics().clone();
    println!(
        "=== GLACIAL CLAPTRAP INTRO UNBLOCKED ===\n\
         stream_in_textures_execs={:?} is_pie_execs={:?} camera_fade_cmds={} dialogs={} training_cmds={} matinee_activations={}",
        diag.op_class_counts.get("Engine.SeqAct_StreamInTextures"),
        diag.op_class_counts.get("Engine.SeqCond_IsPIE"),
        all_fade_cmds.len(),
        all_dialogs.len(),
        all_training_cmds.len(),
        diag.matinee_activations,
    );
    for cmd in &all_fade_cmds {
        println!(
            "  fade_cmd: {} ({}) from={} to={} dur={}s color={:?}",
            cmd.op_name,
            cmd.op_class,
            cmd.state.from_alpha,
            cmd.state.to_alpha,
            cmd.state.duration_sec,
            cmd.state.color
        );
    }
    for d in all_dialogs.iter().take(10) {
        println!("  dialog: event='{}' short_id={:?} speaker={:?}", d.event_name, d.ak_event_id, d.speaker_hint);
    }
    println!("{}", diag.summary_text());

    assert!(
        !diag.unhandled_op_classes.contains_key("Engine.SeqAct_StreamInTextures"),
        "Engine.SeqAct_StreamInTextures must NOT be unhandled"
    );
    assert!(
        !diag.unhandled_op_classes.contains_key("Engine.SeqCond_IsPIE"),
        "Engine.SeqCond_IsPIE must NOT be unhandled"
    );
    assert!(
        !all_fade_cmds.is_empty(),
        "ClaptrapIntro must emit SeqAct_CameraFade_2 without manual op kicking"
    );
    let has_5s_fade = all_fade_cmds
        .iter()
        .any(|c| (c.state.from_alpha - 1.0).abs() < 0.05 && c.state.to_alpha.abs() < 0.05 && (c.state.duration_sec - 5.0).abs() < 0.5);
    assert!(
        has_5s_fade,
        "expected SeqAct_CameraFade_2 (1.0 -> 0.0 over 5.0s) in ClaptrapIntro, got {:?}",
        all_fade_cmds
    );
    let has_claptrap_dialog = all_dialogs
        .iter()
        .any(|d| d.event_name.to_ascii_lowercase().contains("vo_ep2_pt1_01a_live_claptrap"));
    assert!(
        has_claptrap_dialog,
        "expected TriggerDialog_1 (VO_Ep2_Pt1_01a_Live_Claptrap) in ClaptrapIntro, got {:?}",
        all_dialogs
    );
    assert!(
        diag.matinee_activations > 0,
        "expected SeqAct_Interp_1 Matinee activation in ClaptrapIntro"
    );
}
