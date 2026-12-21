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
use ow_mission::kismet::MAX_KISMET_IMPULSES_PER_TICK;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::store::PackageStore;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::{SequenceBringupEvent, World, notify_level_sequence_bringup};

use ow_host::movement::collide::CollisionWorld;
use ow_host::nav::NavMap;
use ow_host::play::world_sync::{GameplayStep, GameplayStepRequest, GameplayWorld};
use ow_host::weapon::Gun;
use ow_host::world::kismet_runtime::{
    KismetRuntime, install_kismet_runtime, kismet_runtime_of, take_frame_outputs,
};
use ow_host::world::matinee::MatineeRuntime;
use ow_host::world::{build_installed, play_balance};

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
    let sub_cmp_bool = alloc_obj(&mut world.vm, t.compare_bool_cls, "CmpBool_0", Some(sub_seq));
    let sub_finish = alloc_obj(&mut world.vm, t.finish_seq_cls, "Finish_0", Some(sub_seq));
    let bool_var = alloc_obj(&mut world.vm, t.var_bool_cls, "Flag_Bool", Some(sub_seq));
    set_prop(&mut world.vm, bool_var, "bValue", Value::Int(0));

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
            Value::Object(Some(sub_cmp_bool)),
            Value::Object(Some(sub_finish)),
            Value::Object(Some(bool_var)),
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

    set_prop(
        &mut world.vm,
        sub_seq,
        "InputLinks",
        Value::array(vec![make_in_link(&t, "EnterSub")]),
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
    let ext_var = alloc_obj(&mut world.vm, t.var_ext_cls, "ExtVar_0", Some(sub_seq));
    set_prop(&mut world.vm, ext_var, "VariableLabel", Value::Str("ExtInt".into()));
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
            Value::Object(Some(set_int_op)),
            Value::Object(Some(fade_op)),
            Value::Object(Some(sub_seq)),
            Value::Object(Some(int_var)),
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

    // Fire RemoteEvent("UnlockGate") -> opens Gate & enters it -> Switch[0] -> Sub_Sequence -> SetBool(true) -> Finish -> SetInt(42)!
    let fired = kismet.borrow_mut().fire_remote_event(&mut world.vm, "UnlockGate", None);
    assert_eq!(fired, 1);
    world.tick(0.02).unwrap();
    assert_eq!(get_prop(&world.vm, bool_var, "bValue"), Value::Int(1));
    assert_eq!(get_prop(&world.vm, int_var, "IntValue"), Value::Int(42));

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
